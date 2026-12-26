//! The transmitter: its own thread ("hl2-tx"), so a slow web layer can't delay a cut.
//!
//! Mic audio (48 kHz) goes through `dsp::tx::TxChain` to I/Q, which is sent as `HLT1` bursts at the radio's real-
//! time rate (paced by the host clock, trimmed by the FIFO level `HLS1` reports). Safety (`plans/transceiver.md`
//! §5.6.2), each a backstop for the one above:
//! - the PTT lease: no renewal from the client for `LEASE` → cut (abort and TX not allowed, at once);
//! - the time-out (TOT), SWR back-off and trip, a forward-power limit, temperature back-off and trip;
//! - the band plan and the TX filter: refused before keying, never switched while keyed;
//! - an SWR sweep (`sweep.rs`) has limits of its own: about 50 mW, and SWR doesn't stop it;
//! - underneath, the gateware's watchdog, maximum key-down and reflected-power trip (written before TX is allowed).

use crate::Write;
use crate::atu::{self, AmpTune, AtuAuto, AtuKind};
use crate::bands::{self, FilterBoard};
use crate::ioboard;
use crate::oc::{self, OcConfig, Transverter};
use crate::sweep;
use crossbeam_channel::{Receiver, Sender};
use dsp::tx::{BLOCK, TxChain, TxMeters, TxMode, TxParams};
use hl2::hls1::{Hls1, TxState};
use hl2::io::StreamSender;
use hl2::{power, proto};
use num_complex::Complex32;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// The PTT lease: cut when the client's renewals stop for this long.
pub const LEASE: Duration = Duration::from_millis(600);
const HLS_SILENCE: Duration = Duration::from_millis(500);
/// Mic audio is buffered this long before the first datagram (network jitter).
const JITTER: Duration = Duration::from_millis(40);
/// RADE: how much later than a voice over's its sending starts, so its first modem frame (V1 120 ms of speech, V2
/// 40 ms) is in hand: each frame is then ready about 70 ms before it's due, what the microphone's frames may be late
/// by before `rade_fill` puts silence in their place (`radetx.rs`).
fn rade_lead(v: rade::Version) -> Duration {
    match v {
        rade::Version::V1 => Duration::from_millis(160),
        rade::Version::V2 => Duration::from_millis(80),
    }
}
/// RADE: how far ahead of what's due the microphone may be (in hand, in the encoder, queued), 48 kHz samples: as
/// far as the lead puts it, a block, and 40 ms of the network's jitter; past that it came late, in a burst, and as
/// much as is over is dropped, so the delay doesn't grow (a gap's silence put the modem back on time).
fn rade_ahead(v: rade::Version) -> usize {
    ((JITTER.as_millis() + rade_lead(v).as_millis() + 40) * 48) as usize + BLOCK - 360
}
/// RADE's modem audio into the chain: peak 1 at −6 dB, the data encoders' level (`DataReq::audio`).
const RADE_AMP: f32 = 0.5;
/// RADE: how much I/Q the chain keeps ready ahead of what's sent (the modem audio waits as audio until then).
const RADE_READY: usize = 3 * BLOCK;
/// The most of RADE's speech kept for the monitor, samples (it comes a block for each block in).
const RADE_SPEECH_MAX: usize = 12 * BLOCK;
/// After RADE's end-of-over frame, this much silence before the burst ends (FreeDV's receivers see the frame whole).
const RADE_TAIL: usize = BLOCK;
/// A tune that bypasses the amplifier waits this long for it to leave operate (and what follows a Pre-PTT tune, for
/// it to be in operate again).
const BYPASS_WAIT: Duration = Duration::from_secs(3);
/// An amplifier bypassed for a tune that reads more than this (W) has keyed: the tune stops.
const BYPASS_MAX_W: f32 = 2.0;
/// After a tune that bypassed the amplifier, its key stays held off this long after the carrier stops.
const PTT_RELEASE: Duration = Duration::from_millis(200);

/// What the ATU says while it tunes.
fn atu_text(why: AtuWhy, via_io: bool) -> String {
    match why {
        AtuWhy::Before { .. } => "tuning first: a new band".into(),
        AtuWhy::Band => "tuning: a new band".into(),
        AtuWhy::Asked if via_io => "waiting for the I/O board's tuner".into(),
        AtuWhy::Asked => "tuning".into(),
    }
}
/// The radio's FIFO level aimed for while keyed (samples): about `rf_delay`.
const FIFO_TARGET: f64 = 1_440.0;
const RF_DELAY_MS: u8 = 30;
const SETTLE_MS: u8 = 10;
const PTT_OUT_MS: u8 = 20;
/// The gateware watchdog (×10 ms) and its key-down limit over the server's own time-out.
const WATCHDOG_10MS: u8 = 50;
const GATEWARE_EXTRA_S: u32 = 10;
/// An ATU tune's reflected-power trip: this times the tune carrier's power (its last peak), so all of it reflected by
/// a tuner searching doesn't trip; at least `TUNE_TRIP_W` (a first tune's, about 1.1 W at the default level), at
/// most `TUNE_TRIP_MAX_W` (the setting's highest), and never under the setting.
const TUNE_TRIP: f32 = 1.5;
const TUNE_TRIP_W: f32 = 1.6;
const TUNE_TRIP_MAX_W: f32 = 10.0;
/// The LNA gain while keyed: the receivers (and a later PureSignal feedback) see the transmitter's leakage at a
/// sane level (at the RX AGC's usual +20 dB, 0.4 W read -31.5 dBFS).
const TX_LNA_DB: i32 = 8;

/// Per-radio transmit limits (the station config's `[radio.tx]`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct TxConfig {
    pub filter_board: FilterBoard,
    pub region: u8,
    /// ISO country code for national additions (GB: the UK's 60 m segments).
    pub country: String,
    pub max_power_w: f32,
    /// The gateware's reflected-power trip (W): over it on two readings in a row (4 to 8 ms), the over ends. 2 W
    /// by default: an amplifier's input or a tuner switching under power hops past 1 W for a few ms at full drive.
    pub max_reflected_w: f32,
    pub swr_backoff: f32,
    pub swr_trip: f32,
    /// Seconds from the start of an over in which the SWR doesn't trip (a tuner recalling a saved setting passes
    /// through high SWR on the way): the back-off, the power limit and the gateware's reflected-power trip still act.
    pub swr_grace_s: f32,
    pub timeout_s: u32,
    /// The tune carrier's own (shorter) time-out.
    pub tune_timeout_s: u32,
    pub temp_warn_c: f32,
    pub temp_backoff_c: f32,
    pub temp_trip_c: f32,
    pub temp_resume_c: f32,
    /// The OC pins: receive filters and each band's own pins (`[radio.tx.oc]`).
    pub oc: OcConfig,
    /// Transverters (`[[radio.tx.transverters]]`).
    pub transverters: Vec<Transverter>,
    /// Per band ("gen": elsewhere): the power meter's and the drive's trims (`[radio.tx.power_cal]`).
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub power_cal: std::collections::BTreeMap<String, BandCal>,
    /// The antenna tuner (`atu.rs`); for a generic one, the longest its tune may take (s) and the most SWR that's a match.
    pub atu: AtuKind,
    pub atu_max_s: f32,
    pub atu_max_swr: f32,
    /// Tuning by itself on a band change: never, at once, or before the band's first transmission.
    pub atu_auto: AtuAuto,
    /// An amplifier after the radio while the tuner tunes: bypassed (at full power or the tune level), or through it.
    pub amp_tune: AmpTune,
    /// An amplifier is fitted (a gain, or a link): set from the radio's settings, not kept here. Without one a tune is
    /// as it always was.
    #[serde(skip)]
    pub amp_fitted: bool,
}

/// A band's power calibration: the forward/reflected meter read against a wattmeter (dB added to what the
/// standard curve says), and the drive's trim (dB, ≤ 0: evens the bands out).
#[derive(Clone, Copy, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct BandCal {
    pub meter_db: f32,
    pub drive_db: f32,
}

impl TxConfig {
    /// Every value in range (a file can say anything): what isn't goes back to its default, and is named.
    pub fn sanitize(&mut self) -> Vec<String> {
        let d = TxConfig::default();
        let mut out = Vec::new();
        let ok = |v: f32, lo: f32, hi: f32| v.is_finite() && (lo..=hi).contains(&v);
        macro_rules! fix {
            ($f:ident, $good:expr, $what:expr) => {
                if !$good {
                    out.push(format!("{} ({:?}): {}; {:?} used", stringify!($f), self.$f, $what, d.$f));
                    self.$f = d.$f.clone();
                }
            };
        }
        fix!(max_power_w, ok(self.max_power_w, 0.1, 10.0), "0.1–10 W");
        fix!(max_reflected_w, ok(self.max_reflected_w, 0.05, 10.0), "0.05–10 W");
        fix!(swr_backoff, ok(self.swr_backoff, 1.1, 10.0), "1.1–10");
        fix!(
            swr_trip,
            ok(self.swr_trip, 1.2, 10.0) && self.swr_trip >= self.swr_backoff,
            "1.2–10, at or above the back-off"
        );
        fix!(swr_grace_s, ok(self.swr_grace_s, 0.0, 10.0), "0–10 s");
        fix!(timeout_s, (1..=3600).contains(&self.timeout_s), "1–3600 s");
        fix!(tune_timeout_s, (1..=600).contains(&self.tune_timeout_s), "1–600 s");
        fix!(atu_max_s, ok(self.atu_max_s, atu::MAX_S.0, atu::MAX_S.1), "3–60 s");
        fix!(atu_max_swr, ok(self.atu_max_swr, atu::MAX_SWR.0, atu::MAX_SWR.1), "1.1–10");
        fix!(temp_trip_c, ok(self.temp_trip_c, 30.0, 90.0), "30–90 °C");
        fix!(
            temp_backoff_c,
            ok(self.temp_backoff_c, 25.0, 90.0) && self.temp_backoff_c < self.temp_trip_c,
            "25–90 °C, under the trip"
        );
        fix!(
            temp_warn_c,
            ok(self.temp_warn_c, 20.0, 90.0) && self.temp_warn_c <= self.temp_trip_c,
            "20–90 °C, at or under the trip"
        );
        fix!(
            temp_resume_c,
            ok(self.temp_resume_c, 20.0, 90.0) && self.temp_resume_c < self.temp_trip_c,
            "20–90 °C, under the trip"
        );
        if let Err(e) = oc::check(&self.oc) {
            out.push(format!("oc: {e}; none used"));
            self.oc = d.oc.clone();
        }
        if let Err(e) = oc::check_transverters(&self.transverters) {
            out.push(format!("transverters: {e}; none used"));
            self.transverters.clear();
        }
        if let Err(e) = Self::check_power_cal(&self.power_cal) {
            out.push(format!("{e}; none used"));
            self.power_cal.clear();
        }
        out
    }

    /// What's wrong with the power calibration, if anything.
    pub fn check_power_cal(cal: &std::collections::BTreeMap<String, BandCal>) -> Result<(), String> {
        for (b, c) in cal {
            if b != oc::GENERAL && !oc::BANDS.iter().any(|x| x.0 == b) {
                return Err(format!("power calibration: no band \"{b}\""));
            }
            if !(c.meter_db.is_finite() && c.meter_db.abs() <= 10.0) {
                return Err(format!("power calibration ({b}): the meter's trim within ±10 dB"));
            }
            if !(c.drive_db.is_finite() && (-20.0..=0.0).contains(&c.drive_db)) {
                return Err(format!("power calibration ({b}): the drive's trim 0 to −20 dB"));
            }
        }
        Ok(())
    }
}

impl Default for TxConfig {
    fn default() -> Self {
        TxConfig {
            filter_board: FilterBoard::None,
            region: 1,
            country: String::new(),
            max_power_w: 5.0,
            max_reflected_w: 2.0,
            swr_backoff: 2.0,
            swr_trip: 3.0,
            swr_grace_s: 2.0,
            timeout_s: 600,
            tune_timeout_s: 60,
            temp_warn_c: 45.0,
            temp_backoff_c: 48.0,
            temp_trip_c: 52.0,
            temp_resume_c: 45.0,
            oc: OcConfig::default(),
            transverters: Vec::new(),
            power_cal: Default::default(),
            atu: AtuKind::default(),
            atu_max_s: atu::DEFAULT_MAX_S,
            atu_max_swr: atu::DEFAULT_MAX_SWR,
            atu_auto: AtuAuto::default(),
            amp_tune: AmpTune::default(),
            amp_fitted: false,
        }
    }
}

/// A generated test signal in place of the mic.
#[derive(Clone, Debug, PartialEq)]
pub struct TestSignal {
    pub f1: f32,
    /// A second tone (two-tone test).
    pub f2: Option<f32>,
    /// The peak of the sum, dB from full drive (0: a mic at the chain's nominal level).
    pub level_db: f32,
    /// Through the audio chain; otherwise straight to the modulator (every audio process off).
    pub processed: bool,
}

/// The transmit time-out in force for a configured one: inside the gateware's key-down limit, less the margin it's set
/// over the time-out (`GATEWARE_EXTRA_S`), so the server's own time-out always comes first.
pub fn effective_timeout_s(timeout_s: u32, long_key: bool) -> u32 {
    let cap = if long_key { proto::MAX_KEY_S } else { proto::MAX_KEY_S_8 } as u32;
    timeout_s.min(cap - GATEWARE_EXTRA_S)
}

/// A two-tone's second tone waits this long into the over (samples at 48 kHz), then rises over `TONE_RISE`: an
/// amplifier that counts the drive's frequency before it amplifies (an ACOM) can't count two tones far apart, and
/// stays keyed with no output; once it has counted the first tone alone it carries on with both.
const TONE_LEAD: usize = 24_000;
/// The second tone's default: 190 Hz above the first's 1 kHz, as an ACOM amplifies two tones under 200 Hz apart.
pub const TONE_F2_HZ: f32 = 1_190.0;
const TONE_RISE: usize = 960;

/// The second tone's gain, `made` samples into the over.
fn second_tone_gain(made: usize) -> f32 {
    if made < TONE_LEAD {
        0.0
    } else if made < TONE_LEAD + TONE_RISE {
        1.0 - fade(made - TONE_LEAD, TONE_RISE)
    } else {
        1.0
    }
}

/// A raised-cosine fade from 1 to 0 over `n` samples: sample `i`'s gain.
fn fade(i: usize, n: usize) -> f32 {
    0.5 * (1.0 + (std::f32::consts::PI * (i + 1) as f32 / n as f32).cos())
}

/// Corrupt slow-ADC frames stood in for in a row, at most.
const CORRUPT_MAX: u32 = 3;

/// HLS1 fault bits that mean the gateware stopped a transmission (TX still allowed): TX inhibit input,
/// over-temperature, reflected power, not settled, key-down limit, clock (gateware 74.204 on: the AD9866 PLL lost
/// lock). (An underrun, bit 0, stops it only if the radio unkeys too: the gateware rides through a short one; see
/// `hls1`.)
const STOP_FAULTS: u16 = 1 << 5 | 1 << 6 | 1 << 7 | 1 << 8 | 1 << 9 | 1 << 11;
const UNDERRUN: u16 = 1;
const OVERFLOW: u16 = 1 << 1;
/// A gap this long between the transmit loop's turns while keyed is logged (the radio's FIFO holds ~30 ms ahead).
const STALL_LOG: Duration = Duration::from_millis(12);

/// Samples the radio's FIFO ran dry for, when what's due (`due`) is more than `sent` + the FIFO's level: the host
/// was held up for longer than the FIFO lasts. (The trim holds the level the radio reports as each datagram lands at
/// `FIFO_TARGET`, so level + (due − sent) stays at about `FIFO_TARGET` between datagrams: the FIFO is empty once
/// what's due is that much ahead. A catch-up of more would leave the next datagram no room: fault overflow.)
fn ran_dry(due: u64, sent: u64) -> Option<u64> {
    let full = FIFO_TARGET as u64;
    (due > sent + full).then(|| due - sent - full)
}

/// The timeline's start once a burst's first datagram has gone: a datagram's time after the moment it went. The
/// radio sequences from that datagram's arrival and keys `rf_delay` later, so the timeline counts from then, not from
/// before the send (a stall between the two would put the rest that much early, into a FIFO with little room), and
/// it counts the first datagram as sent ahead: at the real-time rate after it, the FIFO holds `FIFO_TARGET` when the
/// radio keys (`rf_delay`'s 1,440 samples) instead of a datagram more, 600 samples short of full instead of 240.
fn first_sent() -> Instant {
    Instant::now() + Duration::from_micros(7_500)
}

/// Tests: a hold-up of the transmit loop (µs, taken once), as a busy computer's: as a burst's first datagram falls
/// due (`STALL_DUE_US`), or between reading the clock and sending it (`STALL_SEND_US`).
#[cfg(test)]
static STALL_DUE_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg(test)]
static STALL_SEND_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg(test)]
fn test_stall(us: &std::sync::atomic::AtomicU64, now: Instant) -> Instant {
    match us.swap(0, Ordering::SeqCst) {
        0 => now,
        us => {
            std::thread::sleep(Duration::from_micros(us));
            Instant::now()
        }
    }
}

/// The mic audio queued (with its I/Q) that a voice over keeps in hand: what `JITTER` buffers at its start.
const VOICE_RESERVE: usize = 1_920;

/// Drops up to `k` of the oldest queued samples (I/Q first, then mic); returns how many.
fn drop_queued(iq: &mut VecDeque<Complex32>, mic: &mut VecDeque<f32>, k: u64) -> u64 {
    let from_iq = (k as usize).min(iq.len());
    iq.drain(..from_iq);
    let from_mic = (k as usize - from_iq).min(mic.len());
    mic.drain(..from_mic);
    (from_iq + from_mic) as u64
}

/// A frame's slow-ADC readings corrupt: forward, reverse and current all near the top of their 12 bits at once, and
/// the temperature impossible (over 12 bits, or outside −20..150 °C).
/// How long an over waits at most for the radio to say the last one is over (`radio_ending`).
const RADIO_ENDING_MAX: Duration = Duration::from_millis(500);

fn corrupt_adc(h: &Hls1) -> bool {
    let t = h.temperature_c();
    h.fwd >= 3800 && h.rev >= 3800 && h.current >= 3800 && !(h.temp <= 4095 && (-20.0..150.0).contains(&t))
}

/// What to transmit.
#[derive(Clone, Debug, PartialEq)]
pub struct TxSpec {
    /// The carrier (suppressed in SSB), Hz.
    pub freq_hz: f64,
    pub params: TxParams,
    /// Digital drive, dB (≤ 0): the I/Q scale.
    pub drive_db: f32,
    /// The radio's 4-bit drive (0..15).
    pub drive4: u8,
    /// The transverter in use (by name), if any: it counts while the frequency is in its IF window.
    pub xvtr: Option<String>,
    /// PA on (off: the low-level output only).
    pub pa: bool,
    /// The gateware's loopback: no RF; every receiver sees the DAC samples.
    pub loopback: bool,
    /// A test signal in place of the mic (while its button is on).
    pub test: Option<TestSignal>,
    /// The test signal's settings, kept while it's off (so they can be set before it goes on).
    pub test_cfg: TestSignal,
    /// The tune carrier's level, dB from full drive (≤ 0), on top of `drive_db`.
    pub tune_db: f32,
    /// CW: the mode (keying from key events and text; the gateware shapes the carrier) and its settings.
    pub cw: bool,
    pub cw_cfg: CwSpec,
    /// Mute the receivers while keyed (not in loopback, where hearing the transmitter is the point).
    pub rx_mute: bool,
    /// The radio's PTT output (an external amplifier's key) follows TX; off: held off (0x34 [6]).
    pub ptt_out: bool,
    /// RADE (FreeDV's digital voice): the microphone through its encoder (`radetx.rs`), the modem signal through the
    /// chain with the data settings (`params.mode` DigU or DigL, the sideband; its mic gain and Input NR are the
    /// encoder's front's).
    pub rade: bool,
    /// Which RADE: V1 or V2 (they don't receive each other).
    pub rade_version: rade::Version,
    /// The station's callsign: RADE sends it with each over, V1 at its end, V2 through it (none, or one it can't
    /// send: refused).
    pub call: String,
}

/// CW keying settings.
#[derive(Clone, Debug, PartialEq)]
pub struct CwSpec {
    /// Text sending speed.
    pub wpm: f32,
    /// How long the transmitter stays on after the last key-up (break-in delay), ms.
    pub hang_ms: u32,
    /// Key events play this long after they happen, so network jitter never reaches the air, ms.
    pub lead_ms: u32,
}

impl Default for CwSpec {
    fn default() -> Self {
        CwSpec { wpm: 20.0, hang_ms: 400, lead_ms: 60 }
    }
}

impl TxSpec {
    /// The chain's settings: a test signal that isn't to be processed gets the data chain (flat, the passband and
    /// ALC kept).
    pub fn chain_params(&self) -> TxParams {
        // (RADE: the modem signal's chain, whatever goes into the encoder: a test signal is speech to it)
        if self.rade && !self.cw {
            return crate::radetx::chain_params(self.params.mode);
        }
        match &self.test {
            Some(t) if !t.processed => {
                let mut p = TxParams::data(self.params.mode);
                p.low_hz = self.params.low_hz;
                p.high_hz = self.params.high_hz;
                p.am_carrier = self.params.am_carrier;
                p.fm_deviation_hz = self.params.fm_deviation_hz;
                p.fm_preemphasis = self.params.fm_preemphasis;
                p.fm_ctcss_hz = self.params.fm_ctcss_hz;
                p
            }
            _ => self.params.clone(),
        }
    }
}

impl Default for TxSpec {
    fn default() -> Self {
        TxSpec {
            freq_hz: 14.2e6,
            params: TxParams::full(dsp::tx::TxMode::Usb),
            // (full drive: the profiles make the most of it, and the power limit and its back-off guard it)
            drive_db: 0.0,
            drive4: 15,
            xvtr: None,
            pa: true,
            loopback: false,
            test: None,
            test_cfg: TestSignal { f1: 1_000.0, f2: Some(TONE_F2_HZ), level_db: -6.0, processed: false },
            tune_db: -12.0,
            cw: false,
            cw_cfg: CwSpec::default(),
            rx_mute: true,
            ptt_out: true,
            rade: false,
            rade_version: rade::Version::V1,
            call: String::new(),
        }
    }
}

/// A data transmission from an encoder (FT8, FT4, ...): its whole waveform, placed in time. Sample *i* is on the
/// air at `at` + *i* / 48 kHz: started late, it starts part way in (WSJT-X's "late starts"), never shifted.
#[derive(Clone, Debug)]
pub struct DataReq {
    /// The client's id for it (nonzero).
    pub id: u32,
    /// The waveform, 48 kHz, peak 1 (as a test tone at 0 dB: full drive at the chain's nominal level).
    pub audio: Arc<Vec<f32>>,
    /// When sample 0 belongs on the air.
    pub at: Instant,
    /// The carrier, Hz, for this transmission only: the transmitter's own comes back after.
    pub freq_hz: f64,
    /// How its audio goes on that carrier.
    pub emission: Emission,
    /// The audio passband it needs (Hz of audio: above the carrier in USB, under it in LSB): the chain's filter, and
    /// the band-plan check. (FM: only the top counts, the audio passes from 0.)
    pub low_hz: f32,
    pub high_hz: f32,
    /// Its level, dB from full drive (≤ 0), on top of the drive. (The transmitter's power, in FM too: the deviation is
    /// the audio's, whatever the level.)
    pub level_db: f32,
    /// What it is, for every page's status and the log ("FT8 on B").
    pub label: String,
    /// Its mode, for the TX log ("FT8", "RTTY").
    pub mode: String,
    /// What it sends (a streamed one says as it goes: `DataStream::text`), for the TX log.
    pub text: String,
    /// Streamed (RTTY: text fed as it's typed): the waveform from here as it goes, `audio` unused; it ends when the
    /// stream does. Its sample 0 at `at`, never started part way in.
    pub stream: Option<Stream>,
    /// Its signal's envelope, as its encoder declares it: how near full scale it goes out.
    pub envelope: Envelope,
    /// The radio's drive (0–15) and the digital drive (dB) for it, on a band the transmitter isn't set for; None: as
    /// they're set, and as they change while it goes.
    pub drive: Option<(u8, f32)>,
}

/// How a data transmission's audio goes on its carrier.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Emission {
    /// Audio at f Hz goes out at the carrier + f: what digital modes use on every band.
    #[default]
    Usb,
    /// ...at the carrier − f: the spectrum mirrored (HF packet's custom).
    Lsb,
    /// The audio on an FM carrier, this deviation (Hz) at the waveform's peak: as it's made, flat (no pre-emphasis, no
    /// CTCSS tone, nothing that bends it).
    Fm { deviation_hz: f32 },
}

/// The chain for a data transmission: the data settings with its passband, as near full scale as its envelope allows
/// (see `Envelope`). One that moves goes as a data mode (DigU, the same sideband): in USB the chain takes it for voice,
/// and its peak leveller brings it back up to the ALC whatever level it was sent at.
fn data_params(req: &DataReq) -> TxParams {
    use dsp::tx::TxMode;
    let constant = req.envelope == Envelope::Constant;
    let p = |mode| TxParams {
        low_hz: req.low_hz,
        high_hz: req.high_hz,
        constant_envelope: req.envelope != Envelope::Varying,
        ..TxParams::data(mode)
    };
    match (req.emission, constant) {
        (Emission::Usb, true) => p(TxMode::Usb),
        (Emission::Usb, false) => p(TxMode::DigU),
        (Emission::Lsb, true) => p(TxMode::Lsb),
        (Emission::Lsb, false) => p(TxMode::DigL),
        // (FM: the carrier's envelope never moves, whatever the audio's does)
        (Emission::Fm { deviation_hz }, _) => TxParams {
            constant_envelope: true,
            fm_deviation_hz: deviation_hz,
            fm_preemphasis: false,
            fm_ctcss_hz: 0.0,
            dc_block: false,
            ..p(TxMode::Fm)
        },
    }
}

/// A data transmission's audio into the chain, and its I/Q out of it: the gains that give its level. A sideband's level
/// is its audio's; an FM carrier's power is its own, and the audio stays at full deviation.
fn data_gains(req: &DataReq) -> (f32, f32) {
    let g = |db: f32| 10f32.powf(db / 20.0);
    match req.emission {
        Emission::Usb | Emission::Lsb => (g(req.level_db.min(0.0) - 6.0), 1.0),
        Emission::Fm { .. } => (g(-6.0), g(req.level_db.min(0.0))),
    }
}

/// A data signal's envelope. Every encoder declares its own (no default), since it decides how near full scale the
/// signal goes out: the chain keeps 1.5 dB of headroom under full scale for signals whose peaks overshoot, which a
/// constant envelope doesn't need.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Envelope {
    /// The amplitude never moves: frequency-shift keying with continuous phase and shaped shifts (FT8, FT4, WSPR,
    /// RTTY). No peaks to keep headroom for: it goes out 0.5 dB under full scale, the radio's full power (the
    /// 0.5 dB: the band-pass's overshoot as a tone starts or shifts, under the ALC's ceiling).
    Constant,
    /// The amplitude moves: PSK31 (its envelope falls to nothing at each phase reversal), multi-tone and OFDM
    /// modes, several signals at once. Its peaks need the headroom, or the ALC would cut them (distortion,
    /// splatter): it goes out as voice does, peaks at −1.5 dBFS.
    Varying,
    /// The amplitude moves, but its encoder has measured how high it goes and sends its envelope's peaks at full scale,
    /// so it needs no more headroom than a constant one: they go out as high as FT8 does (packet).
    Peaked,
}

/// A streamed transmission's waveform (48 kHz, its envelope's peak 1), made as it goes.
pub trait DataStream: Send {
    /// Up to `out.len()` samples; fewer: the stream has ended (after them).
    fn fill(&mut self, out: &mut [f32]) -> usize;
    /// How many samples it is ahead of the air (the chain's delay, the radio's FIFO, the transmitter's buffer): for
    /// what it says has gone out.
    fn set_lag(&mut self, samples: u64);
    /// The text that has gone out so far (the TX log's).
    fn text(&self) -> String;
}

/// A shared [`DataStream`]: the transmitter pulls from it, its owner (the session) feeds it and reads its progress.
#[derive(Clone)]
pub struct Stream(pub Arc<Mutex<dyn DataStream>>);

impl std::fmt::Debug for Stream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Stream")
    }
}

/// Where a data transmission is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataState {
    Queued,
    /// Keyed ahead of its start (the radio's relays and sequencing), silence going out.
    Armed,
    OnAir,
    Done,
    Cancelled,
    Refused,
    Failed,
}

impl DataState {
    pub fn finished(self) -> bool {
        matches!(self, DataState::Done | DataState::Cancelled | DataState::Refused | DataState::Failed)
    }
}

/// A data transmission's state, sent on every change (to `Tx::data_events`) and kept in `TxStatus::data`.
#[derive(Clone, Debug, PartialEq)]
pub struct DataStatus {
    pub id: u32,
    pub state: DataState,
    /// Why it was refused, cancelled or failed.
    pub reason: String,
    /// When its first sample is (was) on the air, and its last.
    pub start: Option<Instant>,
    pub end: Option<Instant>,
    pub label: String,
}

/// Keyed this long before a data transmission's first sample is due on the air.
pub const DATA_LEAD: Duration = Duration::from_millis(250);

/// Why a data transmission never started that could be asked for again: something else had the transmitter.
pub const DATA_BUSY: &str = "the transmitter is busy (PTT, tune, CW, the tuner or an SWR sweep)";
pub const DATA_OTHER: &str = "another data transmission is on the air";
pub const DATA_REPLACED: &str = "replaced";
/// ...or stopped it, on the air or before.
pub const DATA_OPERATOR: &str = "the operator (PTT, tune or the key)";

/// How a data transmission's over ends when all of it went out.
const DATA_SENT: &str = "data sent";
/// A waveform changed on the air crossfades into the new one over this many samples (10 ms).
const DATA_FADE: i64 = 480;

pub enum TxCmd {
    Config(TxConfig),
    /// Diversity: use this radio's receive filters (its transmitter's status and its filter board), or one's own.
    FollowRx(Option<(Arc<Mutex<TxStatus>>, bands::FilterBoard)>),
    Spec(TxSpec),
    /// `Spec` from one of several clients (`by`, not 0): each has its own, and the transmitter one, the last sent. So a
    /// client sends its own again before each thing that keys (`keying`), or it would go out on another's frequency, in
    /// its mode: then it's taken only if the transmitter has another's, and not from under what that one has on the air.
    Own {
        by: u64,
        spec: TxSpec,
        keying: bool,
    },
    /// The operator's PTT (the button, the space bar, the voice keyer, a recording played on the air): it wins
    /// over a data or a program's transmission (stopping it).
    Ptt(bool),
    /// PTT for a program (CAT, TCI) or VOX: never takes the transmitter from anything else (refused while a data or
    /// a program's transmission has it), and its release never ends one.
    PttAuto(bool),
    /// The client's lease renewal.
    Renew,
    /// Mic audio, 48 kHz, −1..1.
    Audio(Vec<f32>),
    Tune(bool),
    /// Frequency calibration, ppm.
    Ppm(f64),
    /// CW: a key edge at the client's time (ms, its own clock); text to send; stop (drop what's queued, key up).
    CwKey {
        down: bool,
        client_ms: f64,
    },
    /// Text, at a speed (WPM; 0: the set speed).
    CwText(String, f32),
    CwStop,
    /// Rehearse: the mic (or the test signal) through the chain without keying, for the monitor.
    Rehearse(bool),
    /// "Match my voice": start measuring the microphone afresh (true; on the air or rehearsing, until it has its
    /// speech) or stop (false). The result is in the status; the page sets it as the correction.
    VoiceMatch(bool),
    /// Acknowledge a latched protection trip.
    Clear,
    /// A data transmission: a new one (queued until it's due), or a new waveform for the one with this id (queued:
    /// replaced; on the air: carried on from the sample it had reached). One at a time: a different id while one is
    /// on the air is refused.
    Data(DataReq),
    /// Drop the data transmission with this id (0: whichever), if queued; `now`: stop it on the air too (faded).
    DataCancel {
        id: u32,
        now: bool,
    },
    /// The TX-time LNA gain (dB, −12..31): the feedback level PureSignal hears; applied at once, keyed or not.
    TxLna(i32),
    /// Tune the antenna tuner the radio has (`TxConfig::atu`): the I/O board's if one is fitted, else an AH-4 on the
    /// radio's ATU port (the gateware's handshake); or a generic one, the tune carrier until the SWR holds steady (`atu.rs`).
    /// False stops it.
    Atu(bool),
    /// A program's own transmission (HPSDR): keyed at its carrier (Some), or let go (None). Refused while anything
    /// else has the transmitter; the operator (PTT, tune, the key) stops it. Only a key starts one: a program whose
    /// over was stopped or refused keys again by letting go and keying again.
    ExtKey(Option<ExtSpec>),
    /// A new carrier or drive for the program's over on the air (as its VFO moves); nothing if none is.
    ExtSet(ExtSpec),
    /// The program's I/Q (48 kHz, its own modulation; full scale 1), sent as it is: the chain is bypassed, the
    /// drive, back-off, the band's power trim and PureSignal still apply. It renews the over's lease (only a
    /// program's own over: it never keeps anyone else's on the air).
    ExtIq(Vec<Complex32>),
    /// The operator stops a program's transmission (the PTT button while one has the transmitter).
    ExtStop,
    /// An SWR sweep of one band (`sweep.rs`): refused while anything has the transmitter. It keeps the lease's rules
    /// (the page renews it) and anything the operator does stops it; its readings and end go to `Tx::sweeps`.
    Sweep(sweep::Req),
    SweepStop,
    /// The receive filters as a sweep of the band at this frequency wants them (its own low-pass, the high-pass out),
    /// to hear it before and leave the relays be between bands; None: as they should be. It lasts 5 s unless said
    /// again or a sweep is running.
    SweepListen(Option<f64>),
    Stop,
}

/// A program's transmission: its carrier, its drive (the session's caps it), and what it's called in the log.
#[derive(Clone, Debug, PartialEq)]
pub struct ExtSpec {
    pub freq_hz: f64,
    /// The program's 4-bit drive (0..15): the lower of it and the session's goes out.
    pub drive4: u8,
    /// The log's mode and label ("HPSDR", the program's name).
    pub mode: String,
    pub label: String,
}

/// An SWR sweep under way.
struct SweepRun {
    req: sweep::Req,
    /// The transmitter's own spec, back after it; a config that came meanwhile.
    saved: TxSpec,
    cfg: Option<TxConfig>,
    stage: SweepStage,
    level_db: f32,
    reads: Vec<(u16, u16)>,
    zero: f32,
    /// I/Q samples made (the first are silence).
    made: usize,
    /// Levels tried.
    levels: usize,
    /// Forward readings in a row over `sweep::MAX_FWD_W`.
    over: u32,
    how: Option<sweep::How>,
}

enum SweepStage {
    /// The filters, antennas and limits are written; keyed then.
    Prep(Instant),
    /// Keyed, nothing sent: the meter's zero, from the first reading on.
    Zero(Option<Instant>),
    /// The level found, and then the band's frequencies (by number): readings count from then.
    Level(Instant),
    Point(usize, Instant),
    /// Unkeying.
    Ending,
    /// The radio's own sequence runs out; the spec and limits back then.
    After(Instant),
}

/// The filters and antennas get this long before a sweep keys (the writes, then the relays).
const SWEEP_PREP: Duration = Duration::from_millis(120);
/// Silence sent first, samples (70 ms), and how much of it the meter's zero is read over.
const SWEEP_SILENCE: usize = 3_360;
const SWEEP_ZERO: Duration = Duration::from_millis(45);
/// After it unkeys: the radio's buffer, hold and relays, with margin.
const SWEEP_AFTER: Duration = Duration::from_millis(150);
/// How an over of one that measured all of its band ends.
const SWEEP_DONE: &str = "band measured";
/// A sweep's carrier is narrow: the bands are checked over it ± this (its frequencies are `sweep::EDGE_HZ` in).
const SWEEP_SPAN_HZ: f64 = 400.0;

struct ExtRun {
    saved: TxSpec,
    drive4: u8,
    /// The program's last two samples (the fade at its end carries on from them).
    last: [Complex32; 2],
}

/// A program's signal is its own: the bands are checked over its carrier ± this (either sideband, a wide mode).
const EXT_SPAN_HZ: f64 = 3_000.0;

/// The program's I/Q kept in hand at most (200 ms): more (its clock ahead of the radio's) is dropped, oldest first.
const EXT_MAX: usize = 9_600;

/// What an over went out with: its carrier (a data transmission's own, not the transmitter's), drive and passband.
#[derive(Clone, Debug, PartialEq)]
pub struct OnAir {
    pub freq_hz: f64,
    pub drive4: u8,
    pub mode: TxMode,
    pub low_hz: f32,
    pub high_hz: f32,
    pub cw: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TxStatus {
    /// The transmit frequency as set (the carrier, Hz; 0 before one is): an amplifier's band follows it.
    pub freq_hz: f64,
    /// The over on the air, or the last one (None: none yet).
    pub on_air: Option<OnAir>,
    /// The I/Q as sent, its spectrum now (dB from a full-scale tone, `SPEC_POINTS` points across ±`SPEC_HZ`; the
    /// last over's while idle; empty: none yet).
    pub sent_spectrum: Vec<f32>,
    /// The transmitted audio's spectrum now (`audiospec`: dBFS points in log frequency): the chain's output while it
    /// runs (transmitting or rehearsing), and the I/Q as sent while on the air, both as the monitor hears them;
    /// empty while there's none.
    pub audio_spectrum: Vec<f32>,
    pub audio_sent_spectrum: Vec<f32>,
    /// ...and the audio going into the chain (after the mic gain, its first step): before the processing.
    pub audio_in_spectrum: Vec<f32>,
    /// What the CFC does at each of its meter's frequencies, dB; empty while it's off.
    pub cfc_gains: Vec<f32>,
    pub ptt: bool,
    pub tune: bool,
    /// RF may be on (the gateware sequencing or keyed, or tune).
    pub keyed: bool,
    /// A program's transmission (HPSDR) has the transmitter: its log label (the program), empty while none does.
    pub ext: String,
    pub state: Option<TxState>,
    pub faults: Vec<&'static str>,
    /// Why TX stopped or was refused last.
    pub reason: Option<String>,
    /// Why PTT would be refused now (band plan, filter, protection latch, temperature).
    pub refused: Option<String>,
    /// ...because of the frequency or the mode it's set to, by the client `spec_by` (0: none said): not a reason for
    /// another client, whose own aren't there until it keys (`TxCmd::Own`).
    pub refused_by_spec: bool,
    pub spec_by: u64,
    pub warning: Option<String>,
    pub fwd_w: f32,
    /// The config's limits, for the meters' scales: the power ceiling, the SWR where power backs off and where TX cuts.
    pub max_power_w: f32,
    pub swr_backoff: f32,
    pub swr_trip: f32,
    pub rev_w: f32,
    pub swr: Option<f32>,
    pub temp_c: f32,
    pub current_a: f32,
    /// Protection back-off in force, dB (≤ 0).
    pub backoff_db: f32,
    pub meters: TxMeters,
    /// The meters have been read (a status went out): the next block starts them again.
    pub meters_read: bool,
    pub keyed_s: f32,
    /// The time-out of the current over (tune's or the normal one), s; between overs, the next one's.
    pub timeout_s: u32,
    pub fifo: u16,
    /// Mic audio that didn't arrive in time (silence sent), samples, this over.
    pub starved: u64,
    pub filter_oc: u8,
    /// The receive OC code (command 0x00) written, and what its filters let through (Hz: below and above cut).
    pub rx_oc: u8,
    pub rx_pass: (f64, f64),
    /// The ATU: tuning now, and what the last tune came to (failed: no match, a fault, given up; not one stopped).
    pub atu_busy: bool,
    pub atu_failed: bool,
    /// A tune wants the amplifier bypassed: a link puts it in standby (and in operate again after, if it was).
    pub amp_bypass: bool,
    /// The SWR the last tune ended at (a generic tuner's settled reading; else the meter's then), if one was read.
    pub atu_swr: Option<f32>,
    /// The TX-time LNA gain written (dB).
    pub tx_lna_db: i32,
    /// The transverter in use (empty: none).
    pub transverter: String,
    pub atu: String,
    /// The I/O board, if one is fitted.
    pub io: Option<ioboard::IoStatus>,
    /// CW: characters of text still to send.
    pub cw_pending: u32,
    /// The data transmission in hand (queued or on the air), or the last one, as it ended.
    pub data: Option<DataStatus>,
    pub rehearse: bool,
    /// "Match my voice": measuring, how far, and the last result.
    pub voice_match: dsp::tx::VoiceMatchState,
    /// An SWR sweep has the transmitter.
    pub sweep: bool,
}

pub struct Tx {
    pub cmd: Sender<TxCmd>,
    pub status: Arc<Mutex<TxStatus>>,
    pub notify: Arc<Notify>,
    /// Where the processed TX audio goes (48 kHz mono, 20 ms blocks): the TX monitor, for every page listening.
    pub monitor: Monitor,
    /// Where data transmissions' changes go: every session listening (each keeps those it asked for).
    pub data_events: DataEvents,
    /// Where each over's record goes when it ends (the TX log).
    pub overs: OverEvents,
    /// A second monitor: the I/Q as sent, demodulated (the last the server has of it: after Level, the back-off and
    /// PureSignal), beside `monitor`'s chain output. Only while on the air (rehearsing, nothing is sent).
    pub monitor_sent: Monitor,
    pub pd: Arc<Pd>,
    /// Where an SWR sweep's readings and end go.
    pub sweeps: SweepEvents,
    /// The settings in force.
    pub config: Arc<Mutex<TxConfig>>,
    /// Its seat in SO2R (radio 1, 2, or not one of the pair: `so2r`).
    pub so2r: Arc<crate::so2r::Seat>,
    /// The key jack's changes (`Jack`).
    pub jack: JackEvents,
}

/// A monitor's listeners, each its own stream (two pages on one radio both hear it). One that's gone (its receiver
/// dropped) goes from the list at the next block.
pub type Monitor = Arc<Mutex<Vec<tokio::sync::mpsc::Sender<Vec<f32>>>>>;

/// A block to all of a monitor's listeners, never waiting for one (one that's behind misses it).
fn to_monitor(to: &mut Vec<tokio::sync::mpsc::Sender<Vec<f32>>>, a: &[f32]) {
    use tokio::sync::mpsc::error::TrySendError;
    to.retain(|t| !matches!(t.try_send(a.to_vec()), Err(TrySendError::Closed(_))));
}

/// The radio's key jack as it is now (`HLS1` byte 46: tip and ring, debounced by the gateware), with whether the
/// transmitter is in CW: sent when either changes (the first: where they are). The server keys from it: CW, the key
/// or paddles; any other mode, the ring as PTT.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Jack {
    pub tip: bool,
    pub ring: bool,
    pub cw: bool,
}

/// Where the key jack's changes go: taken once, by whoever keys from it.
pub type JackEvents = Arc<Mutex<Option<tokio::sync::mpsc::UnboundedReceiver<Jack>>>>;
pub type SweepEvents = Arc<Mutex<Vec<tokio::sync::mpsc::UnboundedSender<sweep::Event>>>>;
pub type DataEvents = Arc<Mutex<Vec<tokio::sync::mpsc::UnboundedSender<DataStatus>>>>;

/// The data transmission in hand.
struct DataRun {
    req: DataReq,
    state: DataState,
    /// The next sample of the waveform to go into the chain (negative: silence before it).
    pos: i64,
    /// Stop it (on the air: faded), and why.
    cancel: Option<String>,
    /// The transmitter's own spec while this one has it (the carrier and mode it had).
    saved: Option<TxSpec>,
    start: Option<Instant>,
    /// The waveform it was changed from on the air, and where the crossfade out of it starts.
    fade: Option<(Arc<Vec<f32>>, i64)>,
    /// Streamed: its stream has ended (or it was stopped).
    ended: bool,
}

/// PureSignal's correction, shared with whoever learns it: the table applied to the outgoing I/Q, and the I/Q as
/// sent (after it) for the learning to compare with what the receiver heard.
#[derive(Default)]
pub struct Pd {
    /// The correction in use; None: off (the I/Q goes out as the chain made it).
    pub table: Mutex<Option<dsp::pd::Predistorter>>,
    /// What was sent this over, newest last (RF orientation, the DAC's scale: 1 = full scale); the newest
    /// `PD_KEEP` samples. Cleared at each key-down.
    pub sent: Mutex<VecDeque<Complex32>>,
    /// The transmit session running PureSignal on this radio (one at a time: the correction is the radio's).
    pub owner: Mutex<Option<u64>>,
}

/// Two seconds at 48 kHz.
pub const PD_KEEP: usize = 96_000;

enum Phase {
    Idle,
    Over(Over),
    Tune(Instant),
}

struct Over {
    start: Instant,
    /// When sending starts (first audio + jitter), and the pacing's correction (s, + = slower).
    t0: Option<Instant>,
    trim: f64,
    sent: u64,
    index: u32,
    ending: bool,
    /// Samples of the source still to drop: the time the radio's FIFO was dry (see `pace`).
    skip: u64,
    /// A CW over: key bits in place of I/Q.
    cw: Option<CwOver>,
    /// What's kept to send datagrams again after the radio's FIFO overflowed (`recover`).
    rec: Recovery,
}

/// The datagrams of a burst kept, to be sent again if the radio drops some for want of room (`State::recover`).
#[derive(Default)]
struct Recovery {
    /// The newest datagrams sent: (seq, sample index, the datagram), newest last; `HIST` of them.
    hist: VecDeque<(u32, u32, Vec<u8>)>,
    /// The newest seq the radio has surely kept: one before the newest it reported parsing with no overflow since
    /// its faults were last cleared (one before: the report's seq and faults are copied in different clock domains,
    /// so a report of the datagram it dropped can come just before its fault bit is set).
    acked: Option<u32>,
    /// To send again, in order, before anything new.
    resend: VecDeque<Vec<u8>>,
    /// The faults cleared, the first seq sent after: an overflow still reported until a report without it is the
    /// one already handled, and only reports of datagrams sent after the clear say what was kept.
    cleared: Option<u32>,
    clear_seen: bool,
    /// Recoveries this over.
    count: u32,
}

/// Datagrams kept to send again: 240 ms (the radio's report of an overflow comes within a few ms).
const HIST: usize = 32;
/// Recoveries an over makes at most; past that, an overflow ends it as before (the radio runs dry, unkeys).
const RECOVERIES: u32 = 8;

/// `a` is `b` or before it, in seq order (they wrap).
fn seq_le(a: u32, b: u32) -> bool {
    b.wrapping_sub(a) < 1 << 31
}

impl Recovery {
    fn sent(&mut self, seq: u32, index: u32, d: &[u8]) {
        if self.hist.len() == HIST {
            self.hist.pop_front();
        }
        self.hist.push_back((seq, index, d.to_vec()));
    }
}

struct CwOver {
    /// Future key edges, by sample index of the burst, in order.
    edges: VecDeque<(u64, bool)>,
    /// The key at the next sample to send, and the sample the key last went up at.
    key: bool,
    last_up: u64,
    /// Sample index = client ms × 48 + offset (set by the first key event; moves later, never earlier).
    offset: Option<f64>,
    /// Text not yet scheduled, each character with its speed (0: the set speed).
    text: VecDeque<(char, f32)>,
    /// The sample after the last scheduled text element and its gap.
    next_free: u64,
}

struct State {
    sender: StreamSender,
    writes: Sender<Write>,
    /// The "on" write's guard (see `crate::KEY_ON`).
    gate: Arc<crate::KeyGate>,
    status: Arc<Mutex<TxStatus>>,
    notify: Arc<Notify>,
    keyed_flag: Arc<AtomicBool>,
    /// The receivers' audio muted (while keyed, unless in loopback or the user wants to hear).
    mute_flag: Arc<AtomicBool>,
    ppm: f64,
    cfg: TxConfig,
    spec: TxSpec,
    /// The client whose spec it is (`TxCmd::Own`).
    spec_by: u64,
    chain: TxChain,
    phase: Phase,
    mic: VecDeque<f32>,
    iq: VecDeque<Complex32>,
    /// RADE: the encoder, on its own thread (made when first wanted), and its modem audio waiting for the chain.
    rade: Option<crate::radetx::Worker>,
    modem: VecDeque<f32>,
    /// RADE: the speech the encoder took (the front's), for the monitor in place of the modem's sound.
    rade_speech: VecDeque<f32>,
    /// A program's transmission has the transmitter: the session's spec to go back to, and the program's drive.
    ext: Option<ExtRun>,
    burst: u16,
    seq: u32,
    last_renew: Instant,
    latched: Option<String>,
    /// The latch is an SWR trip: it holds only what keys by itself (a decoder's data, a program, VOX); the operator's own
    /// press (PTT, tune, the tuner, the key) is never blocked by it and acknowledges it, each transmission still cut if
    /// the SWR goes over the trip.
    latched_swr: bool,
    temp_hold: bool,
    backoff_db: f32,
    swr_over_since: Option<Instant>,
    last_hls: Option<Hls1>,
    /// The key jack's changes, and the last sent.
    jack_tx: tokio::sync::mpsc::UnboundedSender<Jack>,
    jack_sent: Option<Jack>,
    /// Smoothed temperature (°C), the time of the last plausible reading, and a jump waiting to be confirmed.
    temp_s: Option<f32>,
    temp_bad_since: Option<Instant>,
    /// The radio's current burst number (HLS1): a new burst must differ from it.
    radio_burst: Option<u16>,
    /// When the last HLS1 came: while keyed, silence means power and SWR can't be watched.
    last_hls_at: Instant,
    trace_at: Instant,
    temp_jump: u32,
    bad_logged: u32,
    /// Corrupt slow-ADC readings in a row (each standing in for the last good ones; see `corrupt_adc`).
    corrupt_run: u32,
    dgram: Vec<u8>,
    pairs: Vec<(i16, i16)>,
    written_spec: Option<(f64, u8, u8, bool, bool)>,
    last_end: Option<Instant>,
    /// When the last over ended here, until the radio has said it's idle since (it plays out its FIFO, holds,
    /// lets T/R go and waits `ptt_out_delay` after the last datagram): the next over doesn't start sending before.
    radio_ending: Option<Instant>,
    /// When this over keyed (for the log).
    keyed_at: Option<Instant>,
    /// What the radio last reported while we transmit (its state, faults, ATU state): each change is logged, so a
    /// radio that stops on its own says when and how.
    radio_seen: Option<(TxState, u16, u8)>,
    /// Its last reports while we transmit, for the log when it stops on its own (a stop the gateware only latches if
    /// it lasts the ramp down: a glitch of the inhibit input or a temperature reading leaves no fault).
    radio_recent: VecDeque<(Instant, Hls1)>,
    /// The radio's reflected-power trip is raised for a tune (`limits`): a tuner searching reflects nearly all the
    /// carrier, and over the trip the radio would stop it (without a fault: gone by its ramp's end).
    trip_raised: bool,
    /// The reflected-power trip last written, raw.
    trip_raw: u16,
    /// The forward power of the last tune carrier (W, its peak): a raised trip goes by it.
    tune_fwd_w: Option<f32>,
    /// The radio's address (in the log, as two radios' transmitters log alike).
    radio: String,
    /// Its gateware's key-down limit goes to 4095 s (`proto::Reply::long_key`); without, 255 s.
    long_key: bool,
    /// The over's record as it's made (its summary at TX off, the TX log), and its as-sent spectrum.
    log: OverLog,
    spectrum: SentSpectrum,
    /// The chain's input (after the mic gain), its output and the I/Q as sent, demodulated: their audio spectra for
    /// the status, all in dBFS of the chain's own level.
    aspec_in: crate::audiospec::AudioSpectrum,
    aspec: crate::audiospec::AudioSpectrum,
    aspec_sent: crate::audiospec::AudioSpectrum,
    /// The I/Q as sent isn't the chain's output scaled by nothing: Level turned down, the SWR back-off, or
    /// PureSignal's correction on it (its spectrum goes in the status only then: else it's the same as the output's).
    sent_differs: bool,
    /// This datagram's I/Q as sent (for the spectrum and the as-sent monitor), and what the monitor has yet to have
    /// of it (less than a block).
    sent_now: Vec<Complex32>,
    mon_sent: Vec<Complex32>,
    /// The as-sent monitor, and its own demodulator (FM's keeps a sample).
    monitor_sent: Monitor,
    mon_s: Demod,
    overs: OverEvents,
    /// When a stray tune carrier was last turned off, or the temperature last asked for while held off.
    stray_off_at: Option<Instant>,
    /// Drive-register steps taken off for this CW over (over power or SWR), and when the last was.
    cw_trim: u8,
    trim_at: Option<Instant>,
    /// The tune amplitude last written.
    tune_amp_sent: u16,
    /// The power meter's readings over the last moment, for its peak (PEP).
    pep: Pep,
    swr_gate: SwrGate,
    tone_phase: [f64; 2],
    /// Test-signal samples made since the over began (the second tone's lead-in).
    tone_made: usize,
    /// The PTT output held off (a tune bypassing the amplifier), and the tune at the radio's full power.
    ptt_hold: bool,
    tune_full: bool,
    /// After a bypassing tune, the PTT output held off until then: the carrier gone before an amplifier can key.
    ptt_release: Option<Instant>,
    /// What a Pre-PTT tune held back, waiting (since) for the amplifier to be in operate again.
    resume: Option<(Instant, TxCmd)>,
    monitor: Monitor,
    mon: Demod,
    pd: Arc<Pd>,
    /// The radio's loopback bit is set (from a loopback key-down): cleared once the radio reports idle, or every
    /// receiver would go on hearing the idle DAC (silence) in place of the antenna.
    lpbk_set: bool,
    rx_freqs: RxFreqs,
    rx_oc: Option<u8>,
    /// A diversity partner: the radio it partners (its transmitter's status, where its receive code is, and its
    /// filter board), whose receive filters it uses.
    rx_follow: Option<(Arc<Mutex<TxStatus>>, bands::FilterBoard)>,
    io: ioboard::Shared,
    /// An amplifier's readings while it transmits: the power and SWR at the antenna (`amp::AmpNow`).
    amp: crate::amp::Shared,
    tx_lna: i32,
    /// The TX frequency and antennas written to the I/O board.
    io_written: Option<(u64, u8)>,
    atu: Option<AtuRun>,
    /// The band the tuner was last tuned on (any tune, asked for or not), or last transmitted on: auto-tuning goes by it
    /// (`AtuAuto`). None until the first transmission: a page's frequencies as it opens (a default, then its own) aren't
    /// band changes.
    atu_band: Option<&'static str>,
    /// When the first transmit frequency came (`atu::OPENING`).
    atu_opened: Option<Instant>,
    /// An instant tune due then (the transmit frequency on a new band since a moment before).
    atu_due: Option<Instant>,
    /// When the instant tune first fell due: it waits (an amplifier still moving to the band, the transmitter busy) up
    /// to `atu::AUTO_WAIT` from then.
    atu_due_from: Option<Instant>,
    /// What waits for a Pre-PTT tune: started when the tune ends (the operator letting go drops it).
    atu_then: Option<TxCmd>,
    /// Rehearsing, and the test signal's pace while rehearsing (start, samples made).
    rehearse: bool,
    reh_gen: Option<(Instant, u64)>,
    /// The data transmission in hand, and who hears of its changes.
    data: Option<DataRun>,
    data_events: DataEvents,
    /// The SWR sweep in hand, who hears of it, and the receive filters held for it (the band, until when).
    sweep: Option<SweepRun>,
    sweeps: SweepEvents,
    config: Arc<Mutex<TxConfig>>,
    rx_hold: Option<(f64, Instant)>,
    /// Its seat in SO2R: the transmitter taken on the board as it keys, given back once idle.
    so2r: Arc<crate::so2r::Seat>,
}

/// The monitor's demodulator: the chain's I/Q (upper sideband at + frequencies) back to audio.
#[derive(Default)]
struct Demod {
    prev: Complex32,
    /// FM: de-emphasis and the CTCSS tone's high-pass (as a receiver would), and what they were made for.
    de: Option<(bool, f32, dsp::tx::Biquad, [dsp::tx::Biquad; 2])>,
}

impl Demod {
    fn run(&mut self, p: &TxParams, z: &[Complex32]) -> Vec<f32> {
        let a: Vec<f32> = match p.mode {
            TxMode::Am => {
                let c = p.am_carrier.clamp(0.25, 0.5);
                z.iter().map(|v| (v.norm() - c) / (1.0 - c)).collect()
            }
            TxMode::Fm => {
                let k = 2.0 * std::f32::consts::PI * p.fm_deviation_hz.clamp(500.0, 5_000.0) / 48_000.0;
                let key = (p.fm_preemphasis, p.fm_ctcss_hz);
                if self.de.as_ref().is_none_or(|d| (d.0, d.1) != key) {
                    let de = if key.0 {
                        dsp::tx::Biquad::emphasis(300.0, 3_000.0, 48_000.0, true)
                    } else {
                        dsp::tx::Biquad::unity()
                    };
                    let hp = if key.1 > 0.0 {
                        [dsp::tx::Biquad::highpass(300.0, 0.541), dsp::tx::Biquad::highpass(300.0, 1.307)]
                    } else {
                        [dsp::tx::Biquad::unity(); 2]
                    };
                    self.de = Some((key.0, key.1, de, hp));
                }
                let (_, _, de, hp) = self.de.as_mut().unwrap();
                z.iter()
                    .map(|v| {
                        let d = (v * self.prev.conj()).arg() / k;
                        self.prev = *v;
                        let mut a = de.run(d);
                        for b in hp.iter_mut() {
                            a = b.run(a);
                        }
                        a.clamp(-1.0, 1.0)
                    })
                    .collect()
            }
            _ => z.iter().map(|v| v.re).collect(),
        };
        // (−6 dB: headroom for the codec; the chain's peaks are at its −1 dBFS ceiling)
        a.into_iter().map(|v| 0.5 * v).collect()
    }
}

/// The receivers' frequencies (from the stream thread), for the receive filters.
pub(crate) type RxFreqs = Arc<Mutex<Vec<f64>>>;

/// The transverter in use: the one the spec names, while its frequency is in its IF window.
fn xvtr<'a>(cfg: &'a TxConfig, s: &TxSpec) -> Option<&'a Transverter> {
    let name = s.xvtr.as_deref()?;
    cfg.transverters.iter().find(|x| x.name == name && x.covers(s.freq_hz, s.freq_hz))
}

/// The transmit pins: the board's low-pass for the frequency, the rest a transverter's own, else the band's (None:
/// the filter board has no low-pass for it).
fn tx_oc(cfg: &TxConfig, s: &TxSpec) -> Option<u8> {
    oc::tx_code(cfg.filter_board, &cfg.oc, s.freq_hz, xvtr(cfg, s).map(|x| x.tx_oc))
}

/// An ATU tune under way.
struct AtuRun {
    start: Instant,
    how: AtuHow,
    /// Why: asked for, or by itself on a band change (`AtuAuto`).
    why: AtuWhy,
    /// The transmitter's own spec to go back to after it: a tune at a data transmission's frequency, off the band.
    restore: Option<TxSpec>,
    /// The carrier is on (I/O board: since its tuner asked).
    rf: bool,
    /// The gateware has reported a tuner state (this build may report none).
    seen: bool,
    /// The amplifier bypassed for it; the carrier waiting (since) for it to leave operate.
    bypass: bool,
    waiting: Option<Instant>,
}

/// Why a tune runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AtuWhy {
    /// The ATU button (or a program asking).
    Asked,
    /// The band changed (Instant).
    Band,
    /// Before a transmission on a new band (Pre-PTT): the operator's (PTT, VOX, CAT, the key: the lease holds it), or a
    /// data transmission's or a program's (no lease: they have none).
    Before { leased: bool },
}

/// Which tuner, and how it's told.
enum AtuHow {
    /// The I/O board's tuner.
    Io,
    /// An AH-4 on the ATU port, through the gateware's handshake.
    Ah4,
    /// A generic tuner: the carrier until the SWR holds steady.
    Generic(atu::Settle),
}

/// How long the gateware's AH-4 handshake can take: 71 + 511 + 311 ms, the 4.1 s RF window, 71 ms.
const ATU_GATEWARE: Duration = Duration::from_millis(5_300);
/// How long the I/O board's tuner gets.
const ATU_IO: Duration = Duration::from_secs(10);

pub(crate) fn start(
    sender: StreamSender,
    writes: Sender<Write>,
    gate: Arc<crate::KeyGate>,
    hls: Receiver<Hls1>,
    keyed_flag: Arc<AtomicBool>,
    mute_flag: Arc<AtomicBool>,
    ppm: f64,
    rx_freqs: RxFreqs,
    io: ioboard::Shared,
    amp: crate::amp::Shared,
    radio: String,
    long_key: bool,
) -> std::io::Result<(Tx, std::thread::JoinHandle<()>)> {
    let (ctx, crx) = crossbeam_channel::unbounded();
    let so2r = Arc::new(crate::so2r::Seat::default());
    let status = Arc::new(Mutex::new(TxStatus {
        tx_lna_db: TX_LNA_DB,
        voice_match: dsp::tx::VoiceMatchState { need_s: dsp::voicematch::NEED_S, ..Default::default() },
        ..Default::default()
    }));
    let notify = Arc::new(Notify::new());
    let monitor = Monitor::default();
    let data_events: DataEvents = Arc::new(Mutex::new(Vec::new()));
    let overs: OverEvents = Arc::new(Mutex::new(Vec::new()));
    let sweeps: SweepEvents = Arc::new(Mutex::new(Vec::new()));
    let config = Arc::new(Mutex::new(TxConfig::default()));
    let monitor_sent = Monitor::default();
    let pd = Arc::new(Pd::default());
    let (jack_tx, jack_rx) = tokio::sync::mpsc::unbounded_channel();
    let jack: JackEvents = Arc::new(Mutex::new(Some(jack_rx)));
    let spec = TxSpec::default();
    let mut st = State {
        sender,
        writes,
        gate,
        status: status.clone(),
        notify: notify.clone(),
        keyed_flag,
        mute_flag,
        ppm,
        cfg: TxConfig::default(),
        chain: TxChain::new(spec.chain_params()),
        tone_phase: [0.0; 2],
        tone_made: 0,
        ptt_hold: false,
        tune_full: false,
        ptt_release: None,
        resume: None,
        spec,
        spec_by: 0,
        phase: Phase::Idle,
        mic: VecDeque::new(),
        iq: VecDeque::new(),
        rade: None,
        modem: VecDeque::new(),
        rade_speech: VecDeque::new(),
        ext: None,
        // (A different start each run: the radio still holds the last run's burst number as current.)
        burst: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos() as u16)
            .unwrap_or(0),
        seq: 0,
        last_renew: Instant::now(),
        latched: None,
        latched_swr: false,
        temp_hold: false,
        backoff_db: 0.0,
        swr_over_since: None,
        last_hls: None,
        jack_tx,
        jack_sent: None,
        temp_s: None,
        temp_bad_since: None,
        radio_burst: None,
        last_hls_at: Instant::now(),
        trace_at: Instant::now(),
        temp_jump: 0,
        bad_logged: 0,
        corrupt_run: 0,
        dgram: Vec::with_capacity(1_500),
        pairs: Vec::with_capacity(360),
        written_spec: None,
        last_end: None,
        radio_ending: None,
        keyed_at: None,
        radio_seen: None,
        radio_recent: VecDeque::new(),
        trip_raised: false,
        trip_raw: 0,
        tune_fwd_w: None,
        radio,
        long_key,
        log: OverLog::default(),
        spectrum: SentSpectrum::new(),
        aspec_in: crate::audiospec::AudioSpectrum::new(),
        // (the monitor's demodulated audio is 6 dB under the chain's level: read back up to it)
        aspec: crate::audiospec::AudioSpectrum::scaled(2.0),
        aspec_sent: crate::audiospec::AudioSpectrum::scaled(2.0),
        sent_differs: false,
        sent_now: Vec::with_capacity(360),
        mon_sent: Vec::with_capacity(2 * BLOCK),
        monitor_sent: monitor_sent.clone(),
        mon_s: Demod::default(),
        overs: overs.clone(),
        stray_off_at: None,
        cw_trim: 0,
        trim_at: None,
        tune_amp_sent: 0,
        pep: Pep::default(),
        swr_gate: SwrGate::default(),
        monitor: monitor.clone(),
        mon: Demod::default(),
        rehearse: false,
        reh_gen: None,
        pd: pd.clone(),
        lpbk_set: false,
        rx_freqs,
        rx_oc: None,
        rx_follow: None,
        io,
        amp,
        tx_lna: TX_LNA_DB,
        io_written: None,
        atu: None,
        atu_band: None,
        atu_opened: None,
        atu_due: None,
        atu_due_from: None,
        atu_then: None,
        data: None,
        data_events: data_events.clone(),
        sweep: None,
        sweeps: sweeps.clone(),
        config: config.clone(),
        rx_hold: None,
        so2r: so2r.clone(),
    };
    let t = std::thread::Builder::new().name("hl2-tx".into()).spawn(move || st.run(crx, hls))?;
    Ok((Tx { cmd: ctx, status, notify, monitor, data_events, overs, monitor_sent, pd, sweeps, config, so2r, jack }, t))
}

/// The transmit loop's stalls while keyed: a turn's work and the wait for the next, together over `STALL_LOG`.
struct Stalls {
    /// When the last turn ended, and how long its work took.
    ended: Instant,
    work: Duration,
    /// This over's.
    count: u32,
}

impl Stalls {
    fn new(now: Instant) -> Stalls {
        Stalls { ended: now, work: Duration::ZERO, count: 0 }
    }

    /// A turn begins: the stall before it and how much of that was waiting, if it's one to log (an over's first 20, then
    /// every 100th).
    fn begin(&mut self, now: Instant, idle: bool) -> Option<(Duration, Duration)> {
        if idle {
            self.count = 0;
            return None;
        }
        let waited = now.duration_since(self.ended);
        let gap = waited + self.work;
        if gap < STALL_LOG {
            return None;
        }
        self.count += 1;
        (self.count <= 20 || self.count.is_multiple_of(100)).then_some((gap, waited))
    }

    /// It ends. `prepared`: it keyed a data transmission. Its work is then the chain's setting and its first 100 ms made,
    /// well before any of it is due: no stall.
    fn end(&mut self, began: Instant, now: Instant, prepared: bool) {
        self.ended = now;
        self.work = if prepared { Duration::ZERO } else { now.duration_since(began) };
    }
}

impl State {
    fn run(&mut self, cmds: Receiver<TxCmd>, hls: Receiver<Hls1>) {
        let mut next_status = Instant::now();
        let mut stalls = Stalls::new(Instant::now());
        loop {
            crossbeam_channel::select! {
                recv(cmds) -> c => match c {
                    Ok(TxCmd::Stop) | Err(_) => break,
                    Ok(c) => self.command(c),
                },
                recv(hls) -> h => if let Ok(h) = h { self.hls1(h) },
                default(Duration::from_millis(1)) => {}
            }
            let now = Instant::now();
            let idle = matches!(self.phase, Phase::Idle);
            if let Some((gap, waited)) = stalls.begin(now, idle) {
                tracing::warn!(
                    "transmit loop stalled {:.1} ms while keyed (work {:.1} ms, waiting {:.1} ms; stall {} of this over)",
                    gap.as_secs_f64() * 1e3,
                    (gap - waited).as_secs_f64() * 1e3,
                    waited.as_secs_f64() * 1e3,
                    stalls.count
                );
            }
            self.generate(now);
            self.data_step(now);
            self.data_feed();
            self.sweep_step(now);
            self.rehearse_test(now);
            self.cw_schedule();
            self.rade_take();
            self.rade_fill(now);
            self.pace(now);
            self.watch(now);
            self.atu_step(now);
            self.release_step(now);
            self.resume_step(now);
            self.atu_auto_step(now);
            self.jack_step();
            if matches!(self.phase, Phase::Idle) {
                self.so2r.release();
            }
            if now >= next_status {
                next_status = now + Duration::from_millis(66);
                self.write_rx_oc();
                self.write_io();
                self.publish(now);
            }
            stalls.end(now, Instant::now(), idle && self.data_keyed());
        }
        if !matches!(self.phase, Phase::Idle) {
            self.cut("server stopping");
        }
        self.so2r.release();
        let _ = self.sender.command(0x34, proto::tx_control(false, false, false, false, 0).1);
    }

    /// A client's own spec (`TxCmd::Own`).
    fn own(&mut self, by: u64, spec: TxSpec, keying: bool) {
        if keying {
            let idle = matches!(self.phase, Phase::Idle) && self.atu.is_none();
            // (a program's, a data transmission's and a sweep's carriers are their own: a spec is what they go back to)
            let own_carrier = self.ext.is_some() || self.data_keyed() || self.sweep.is_some();
            if by == self.spec_by || !(idle || own_carrier) {
                return;
            }
        }
        self.spec_by = by;
        self.status.lock().spec_by = by;
        self.command(TxCmd::Spec(spec));
    }

    fn command(&mut self, c: TxCmd) {
        let c = match c {
            TxCmd::Own { by, spec, keying } => return self.own(by, spec, keying),
            c => c,
        };
        let Some(c) = self.sweep_command(c) else { return };
        // A Pre-PTT tune's transmission let go of before the tune ended: neither goes on.
        if self.atu_then.is_some()
            && matches!(
                c,
                TxCmd::Ptt(false) | TxCmd::PttAuto(false) | TxCmd::CwStop | TxCmd::ExtKey(None) | TxCmd::ExtStop
            )
        {
            self.atu_then = None;
            self.atu_end("stopped");
        }
        // The operator wins: PTT, tune, the key or CW text, or the tuner, stops a data transmission (queued or on the
        // air); the operator's own then starts once the transmitter is free (PTT, pressed again).
        let operator = matches!(
            c,
            TxCmd::Ptt(true)
                | TxCmd::Tune(true)
                | TxCmd::CwKey { down: true, .. }
                | TxCmd::CwText(..)
                | TxCmd::Atu(true)
                | TxCmd::ExtStop
        );
        if operator && self.data.is_some() {
            self.data_cancel(0, true, DATA_OPERATOR);
        }
        if self.latched_swr && operator && !matches!(c, TxCmd::ExtStop) {
            tracing::info!("{}: acknowledged by the operator's press", self.latched.as_deref().unwrap_or("SWR trip"));
            self.latched = None;
            self.latched_swr = false;
        }
        if operator && self.ext.is_some() {
            tracing::info!("a program's transmission stopped: the operator (PTT, tune or the key)");
            self.ext_end();
        }
        match c {
            TxCmd::Config(c) => {
                *self.config.lock() = c.clone();
                self.cfg = c;
                self.written_spec = None;
                self.write_spec();
            }
            // A data transmission has the transmitter: its carrier, mode and filter are its own until it ends, and a
            // change to them is what it goes back to. The power isn't: Drive and Level act at once, as on any over.
            // (a program's transmission: the same, its carrier its own)
            TxCmd::Spec(s) if self.ext.is_some() => {
                let x = self.ext.as_mut().unwrap();
                let live = TxSpec { drive_db: s.drive_db, drive4: s.drive4.min(x.drive4), ..self.spec.clone() };
                x.saved = s;
                self.set_spec(live);
            }
            TxCmd::ExtKey(Some(e)) if self.ext.is_none() && self.atu_first(e.freq_hz) => {
                let hz = e.freq_hz;
                if !self.atu_before(TxCmd::ExtKey(Some(e.clone())), hz, false) {
                    self.ext_key(e);
                }
            }
            TxCmd::ExtKey(Some(e)) => self.ext_key(e),
            TxCmd::ExtKey(None) => {
                if self.ext.is_some() {
                    self.unkey();
                }
            }
            TxCmd::ExtSet(e) => {
                if self.ext.is_some() {
                    self.ext_key(e);
                }
            }
            TxCmd::ExtIq(v) => self.ext_iq(v),
            // (done above: the operator's)
            TxCmd::ExtStop => {}
            TxCmd::Spec(s) if self.data_keyed() => {
                let own = self.data.as_ref().and_then(|d| d.req.drive);
                let (drive4, drive_db) = own.unwrap_or((s.drive4, s.drive_db));
                let live = TxSpec { drive_db, drive4, ..self.spec.clone() };
                if let Some(d) = &mut self.data {
                    d.saved = Some(s);
                }
                self.set_spec(live);
            }
            TxCmd::Spec(s) => self.set_spec(s),
            // (done above)
            TxCmd::Own { .. } => {}
            TxCmd::Data(r) => self.data_req(r),
            TxCmd::DataCancel { id, now } => self.data_cancel(id, now, "cancelled"),
            // (CW: the key starts an over)
            TxCmd::Ptt(true) if self.spec.cw => tracing::info!("PTT ignored: the transmitter is in CW (the key sends)"),
            TxCmd::Sweep(r) => self.sweep_start(r),
            TxCmd::SweepStop => {}
            TxCmd::SweepListen(hz) => {
                self.rx_hold = hz.map(|f| (f, Instant::now() + Duration::from_secs(5)));
                self.write_rx_oc();
            }
            TxCmd::FollowRx(f) => {
                self.rx_follow = f;
                self.write_rx_oc();
            }
            TxCmd::Ptt(true) => {
                if !self.atu_before(TxCmd::Ptt(true), self.spec.freq_hz, true) {
                    self.key(false);
                }
            }
            // (the page's PTT going off is the operator's over ending, never a program's: that ends from its side)
            TxCmd::Ptt(false) | TxCmd::PttAuto(false) if self.ext.is_some() => {}
            TxCmd::Ptt(false) => self.unkey(),
            TxCmd::PttAuto(true) if self.ext.is_some() || self.data_keyed() => {
                let why = if self.ext.is_some() { "a program's transmission (HPSDR)" } else { "a data transmission" };
                tracing::info!("PTT for a program or VOX refused: {why} has the transmitter");
                self.status.lock().reason = Some(format!("PTT refused: {why} has the transmitter"));
                self.notify.notify_waiters();
            }
            TxCmd::PttAuto(true) if self.spec.cw => {
                tracing::info!("PTT ignored: the transmitter is in CW (the key sends)")
            }
            TxCmd::PttAuto(true) => {
                if !self.atu_before(TxCmd::PttAuto(true), self.spec.freq_hz, true) {
                    self.key(false);
                }
            }
            TxCmd::PttAuto(false) => self.unkey(),
            TxCmd::Tune(true) => {
                self.restore_trip();
                self.key(true)
            }
            TxCmd::Tune(false) => self.unkey(),
            TxCmd::Ppm(p) => {
                if p != self.ppm {
                    self.ppm = p;
                    // Idle: the spec written again; keyed: the NCO retuned on the fly (as a frequency change is).
                    if matches!(self.phase, Phase::Idle) {
                        self.written_spec = None;
                        self.write_spec();
                    } else {
                        let _ = self.sender.command(0x33, proto::phase_inc(self.spec.freq_hz, self.ppm));
                    }
                }
            }
            TxCmd::Renew => self.last_renew = Instant::now(),
            TxCmd::Audio(a) => {
                if self.spec.test.is_some() || self.data_keyed() || self.ext.is_some() {
                    return;
                }
                if self.rehearsing() {
                    if self.chain.ended() {
                        self.chain.start();
                    }
                    self.mic.extend(a);
                    let excess = self.mic.len().saturating_sub(9_600);
                    self.mic.drain(..excess);
                    self.run_chain();
                    self.iq.clear();
                } else if let Phase::Over(o) = &mut self.phase {
                    if !o.ending {
                        if o.t0.is_none() {
                            // (RADE: its first modem frame takes a frame of speech)
                            let lead = if self.spec.rade && !self.spec.cw {
                                rade_lead(self.spec.rade_version)
                            } else {
                                Duration::ZERO
                            };
                            o.t0 = Some(Instant::now() + JITTER + lead);
                        }
                        let n = a.len();
                        // (RADE: what came late, in a burst, past what the lead holds: dropped, `rade_ahead`)
                        let a = match (&self.rade, o.t0) {
                            (Some(r), Some(t0)) if self.spec.rade && !self.spec.cw && o.cw.is_none() => {
                                o.skip = 0;
                                let due = (Instant::now().saturating_duration_since(t0).as_secs_f64() - o.trim)
                                    .max(0.0)
                                    * 48_000.0;
                                let held =
                                    o.sent as usize + self.iq.len() + self.modem.len() + self.mic.len() + r.in_flight;
                                let room = (due as usize + 360 + rade_ahead(r.version)).saturating_sub(held);
                                let mut a = a;
                                if a.len() > room {
                                    let over = a.len() - room;
                                    a.drain(..over);
                                    tracing::debug!("RADE: {over} microphone samples came late, dropped");
                                }
                                a
                            }
                            _ => a,
                        };
                        self.mic.extend(a);
                        // Clock drift between the mic and the radio: never more than 200 ms behind.
                        let excess = self.mic.len().saturating_sub(9_600);
                        self.mic.drain(..excess);
                        // The radio's FIFO ran dry (see `pace`): what was said meanwhile, arriving now, is dropped, so
                        // the delay doesn't grow; never below the reserve, so it can't run the queue short.
                        if o.skip > 0 {
                            let spare =
                                (self.iq.len() + self.modem.len() + self.mic.len()).saturating_sub(VOICE_RESERVE);
                            let k = o.skip.min(spare as u64).min(n.min(self.mic.len()) as u64) as usize;
                            let at = self.mic.len() - n.min(self.mic.len());
                            self.mic.drain(at..at + k);
                            o.skip -= k as u64;
                        }
                        self.run_chain();
                    }
                }
            }
            TxCmd::Rehearse(on) => {
                if on != self.rehearse {
                    self.rehearse = on;
                    self.reh_gen = None;
                    if matches!(self.phase, Phase::Idle) {
                        self.mic.clear();
                        self.iq.clear();
                        self.chain.start();
                    }
                    self.status.lock().rehearse = on;
                }
            }
            TxCmd::VoiceMatch(on) => {
                if on {
                    self.chain.voice_match_start();
                } else {
                    self.chain.voice_match_cancel();
                }
                self.status.lock().voice_match = self.chain.voice_match();
                self.notify.notify_waiters();
            }
            // (the key's first down on a new band starts the tune, and isn't sent: what's keyed while it runs isn't either)
            TxCmd::CwKey { down: true, .. } if self.spec.cw && self.atu_first(self.spec.freq_hz) => {
                self.atu_tune_at(self.spec.freq_hz, true);
            }
            TxCmd::CwKey { down, client_ms } => self.cw_key(down, client_ms),
            TxCmd::CwText(t, wpm) if self.spec.cw && !t.is_empty() && self.atu_first(self.spec.freq_hz) => {
                let hz = self.spec.freq_hz;
                if !self.atu_before(TxCmd::CwText(t.clone(), wpm), hz, true) {
                    self.cw_text(&t, wpm);
                }
            }
            TxCmd::CwText(t, wpm) => self.cw_text(&t, wpm),
            TxCmd::CwStop => {
                if let Phase::Over(o) = &mut self.phase
                    && let Some(c) = &mut o.cw
                {
                    c.text.clear();
                    let at = o.index as u64;
                    c.edges.retain(|&(s, _)| s < at);
                    c.edges.push_back((at, false));
                    o.ending = true;
                }
            }
            TxCmd::TxLna(db) => {
                let db = db.clamp(-12, 31);
                if db != self.tx_lna {
                    self.tx_lna = db;
                    let _ = self.writes.send(proto::tx_lna(db));
                }
                self.status.lock().tx_lna_db = db;
            }
            TxCmd::Atu(true) => self.atu_start(),
            TxCmd::Atu(false) => self.atu_end("stopped"),
            TxCmd::Clear => {
                self.latched = None;
                self.latched_swr = false;
                let _ = self.writes.send(self.ctl(false, true, false, 0));
                self.lpbk_set = false;
            }
            TxCmd::Stop => {}
        }
    }

    /// Why TX can't happen now, if it can't.
    fn refusal(&self) -> Option<String> {
        self.held().or_else(|| self.spec_refusal()).or_else(|| self.board_refusal())
    }

    /// ...whatever it's set to: a protection latch, SO2R, the temperature.
    fn held(&self) -> Option<String> {
        if let Some(l) = &self.latched {
            return Some(format!("{l}: acknowledge to transmit again"));
        }
        // SO2R: the other radio has the focus, or is transmitting.
        if let Some(r) = self.so2r.refusal() {
            return Some(r);
        }
        if self.temp_hold {
            return Some(format!("too hot: TX resumes below {:.0} °C", self.cfg.temp_resume_c));
        }
        None
    }

    /// ...because of its frequency and mode (`self.spec`).
    fn spec_refusal(&self) -> Option<String> {
        // A transverter chosen but the frequency off its IF: never the bare HF path (full drive, the PA) into it.
        if let Some(x) = self.spec.xvtr.as_ref().and_then(|n| self.cfg.transverters.iter().find(|x| &x.name == n))
            && xvtr(&self.cfg, &self.spec).is_none()
        {
            return Some(format!(
                "{:.4} MHz is outside {}'s IF ({:.3}–{:.3} MHz): tune inside it, or choose a band to leave it",
                self.spec.freq_hz / 1e6,
                x.name,
                x.if_hz / 1e6,
                (x.if_hz + x.width_hz) / 1e6
            ));
        }
        let (lo, hi) = self.emission();
        if !self.allowed(&self.spec, lo, hi) {
            return Some(match xvtr(&self.cfg, &self.spec) {
                Some(x) => format!("{:.4}–{:.4} MHz is outside {}'s IF", lo / 1e6, hi / 1e6, x.name),
                None => format!("{:.4}–{:.4} MHz is outside the bands allowed here", lo / 1e6, hi / 1e6),
            });
        }
        if oc::tx_code(self.cfg.filter_board, &self.cfg.oc, self.spec.freq_hz, None).is_none() {
            return Some("no TX filter covers this frequency".into());
        }
        // An amplifier in line on another band than this frequency's (its settings: "transmit only on its band").
        if self.spec.xvtr.is_none()
            && let Some(r) = self.amp.lock().as_ref().and_then(|a| a.refusal(self.spec.freq_hz))
        {
            return Some(r);
        }
        None
    }

    fn board_refusal(&self) -> Option<String> {
        if let Some(f) = self.io.lock().map(|s| s.fault).filter(|&f| f != 0) {
            return Some(format!("the I/O board reports fault {f}"));
        }
        if self.io.lock().is_some_and(|s| !s.answering(Instant::now())) {
            return Some("the I/O board stopped answering (its faults can't be seen)".into());
        }
        None
    }

    /// The occupied band, Hz.
    fn emission(&self) -> (f64, f64) {
        let f = self.spec.freq_hz;
        if self.sweep.is_some() {
            return (f - SWEEP_SPAN_HZ, f + SWEEP_SPAN_HZ);
        }
        let (lo, hi) = self.spec.params.clamped();
        let (lo, hi) = (lo as f64, hi as f64);
        if self.spec.cw {
            return (f - 100.0, f + 100.0);
        }
        match self.spec.params.mode {
            m if m.is_ssb() && m.lower() => (f - hi, f - lo),
            m if m.is_ssb() => (f + lo, f + hi),
            dsp::tx::TxMode::Fm => {
                (f - hi - self.spec.params.fm_deviation_hz as f64, f + hi + self.spec.params.fm_deviation_hz as f64)
            }
            _ => (f - hi, f + hi),
        }
    }

    fn set_spec(&mut self, s: TxSpec) {
        let keyed = !matches!(self.phase, Phase::Idle);
        if keyed {
            let g_old = tx_oc(&self.cfg, &self.spec);
            let g_new = tx_oc(&self.cfg, &s);
            let x_old = xvtr(&self.cfg, &self.spec).map(|x| x.name.clone());
            let x_new = xvtr(&self.cfg, &s).map(|x| x.name.clone());
            let (lo, hi) = {
                let old = std::mem::replace(&mut self.spec, s.clone());
                let e = self.emission();
                self.spec = old;
                e
            };
            // (the band too, filters alike or not: an amplifier's band, the I/O board, the band's calibration)
            let band_changed = oc::band_name(s.freq_hz) != oc::band_name(self.spec.freq_hz);
            if g_old != g_new
                || x_old != x_new
                || band_changed
                || !self.allowed(&s, lo, hi)
                || s.pa != self.spec.pa
                || s.loopback != self.spec.loopback
                || s.ptt_out != self.spec.ptt_out
            {
                self.status.lock().warning =
                    Some("that change needs TX off first (a filter, band, PA, loopback or PTT output change)".into());
                return;
            }
            // Same filter: retune the NCO on the fly and take the new audio settings.
            if s.freq_hz != self.spec.freq_hz {
                let _ = self.sender.command(0x33, proto::phase_inc(s.freq_hz, self.ppm));
            }
            if s.chain_params() != self.spec.chain_params() {
                self.chain.configure(s.chain_params());
            }
            if s.test.is_some() != self.spec.test.is_some() {
                self.mic.clear(); // (the mic's audio and the generator's don't mix)
            }
            // (Level acts on the next datagram by itself; Drive is the radio's register: written now, keyed or not)
            let d4 = self.drive4();
            self.spec = s;
            if self.drive4() != d4 {
                let _ = self.writes.send(proto::tx_drive(self.drive4().saturating_sub(self.cw_trim), self.pa_on()));
            }
            // (the log keeps the highest drive the over had)
            if self.keyed_at.is_some() {
                let (d4, db) = (self.drive4(), self.spec.drive_db);
                let r = &mut self.log.rec;
                (r.drive4, r.drive_db) = (r.drive4.max(d4), r.drive_db.max(db));
            }
            return;
        }
        if s.chain_params() != self.spec.chain_params() {
            self.chain.configure(s.chain_params());
        }
        let ptt_changed = s.ptt_out != self.spec.ptt_out;
        // (a change makes an instant tune due a moment later, if it's still new then; not before the first transmission,
        // nor a tune's own move to a data transmission's frequency, nor its way back)
        let band = oc::band_name(s.freq_hz);
        // (nothing sent yet: once the page has opened, the band it holds is the tuner's as far as anyone knows; a band
        // change after that, before any transmission, tunes as any other)
        let opened = *self.atu_opened.get_or_insert_with(Instant::now);
        let held = oc::band_name(self.spec.freq_hz);
        if self.atu_band.is_none()
            && opened.elapsed() >= atu::OPENING
            && held != oc::GENERAL
            && self.spec.xvtr.is_none()
        {
            self.atu_band = Some(held);
        }
        if self.atu.is_none()
            && self.data.is_none()
            && self.cfg.atu_auto == AtuAuto::Instant
            && self.atu_band.is_some_and(|b| b != band)
            && band != oc::band_name(self.spec.freq_hz)
        {
            self.atu_due = Some(Instant::now() + atu::SETTLE);
            self.atu_due_from = None;
        }
        self.spec = s;
        if ptt_changed {
            // (in force for the key jack's PTT too)
            let _ = self.writes.send(self.ctl(false, false, false, 0));
        }
        self.write_spec();
    }

    /// The TX registers for the spec (only while unkeyed): NCO, frequency, filter and sequencing, limits, drive.
    fn write_spec(&mut self) {
        if !matches!(self.phase, Phase::Idle) {
            return;
        }
        let oc = tx_oc(&self.cfg, &self.spec).unwrap_or(0);
        let key = (self.spec.freq_hz, oc, self.drive4(), self.pa_on(), self.spec.loopback);
        if self.written_spec == Some(key) {
            return;
        }
        let w = &self.writes;
        let _ = w.send((0x33, proto::phase_inc(self.spec.freq_hz, self.ppm)));
        let _ = w.send((0x01, self.spec.freq_hz.round() as u32));
        let _ = w.send(proto::tx_sequencing(oc, SETTLE_MS, RF_DELAY_MS, PTT_OUT_MS));
        let l = self.limits(false);
        let w = &self.writes;
        let _ = w.send(l);
        self.trip_raised = false;
        let _ = w.send(proto::tx_drive(self.drive4(), self.pa_on()));
        let _ = w.send((0x37, 15));
        let _ = w.send((0x17, 20));
        let _ = w.send(proto::tx_lna(self.tx_lna));
        self.written_spec = Some(key);
        self.status.lock().filter_oc = oc;
    }

    /// `0x36`: the watchdog, the longest key-down and the reflected-power trip; `tune`: the trip raised for a tuner's
    /// search, to `TUNE_TRIP` times the tune carrier's power (at least `TUNE_TRIP_W`), never lowered.
    fn limits(&mut self, tune: bool) -> (u8, u32) {
        // (a sweep's are its own: the band's time and a second, and its power)
        let (max_key, mut max_rev) = match &self.sweep {
            Some(x) => (
                (sweep::limit_ms(x.req.freqs.len()) as u32).div_ceil(1_000) + 1,
                self.cfg.max_reflected_w.min(sweep::TRIP_W),
            ),
            None => (self.timeout_s() + GATEWARE_EXTRA_S, self.cfg.max_reflected_w),
        };
        if tune && self.sweep.is_none() {
            let carrier = self.tune_fwd_w.map_or(TUNE_TRIP_W, |w| w * TUNE_TRIP);
            max_rev = max_rev.max(carrier.max(TUNE_TRIP_W)).min(TUNE_TRIP_MAX_W);
        }
        let cap = if self.long_key { proto::MAX_KEY_S } else { proto::MAX_KEY_S_8 };
        self.trip_raw = power::raw_for_watts(max_rev / 10f32.powf(self.cal().meter_db / 10.0));
        proto::tx_limits(WATCHDOG_10MS, max_key.min(cap as u32) as u16, self.trip_raw)
    }

    /// The trip raised for a tune about to key (`limits`), queued ahead of its "on".
    fn raise_trip(&mut self) {
        let l = self.limits(true);
        let _ = self.writes.send(l);
        self.trip_raised = true;
        tracing::info!("ATU: the reflected-power trip raised to {:.2} W for the tune", self.trip_w());
    }

    /// The trip back to the setting once nothing is tuning (ahead of any other key's "on").
    fn restore_trip(&mut self) {
        if !self.trip_raised {
            return;
        }
        let l = self.limits(false);
        let _ = self.writes.send(l);
        self.trip_raised = false;
        tracing::debug!("the reflected-power trip back to {:.2} W", self.trip_w());
    }

    /// The trip last written, in calibrated W.
    fn trip_w(&self) -> f32 {
        power::watts(self.trip_raw) * 10f32.powf(self.cal().meter_db / 10.0)
    }

    /// The receive pins, when what they should be changes (the receivers, the operating frequency, the config).
    /// (Written keyed too: the gateware holds a change to them until key-off.)
    fn write_rx_oc(&mut self) {
        let code = {
            let f = self.rx_freqs.lock();
            // (held for a sweep: the band's own low-pass and nothing else; a sweep's frequencies never move them)
            let held = self.rx_hold.filter(|h| self.sweep.is_some() || Instant::now() < h.1).map(|h| h.0);
            match held {
                Some(hz) => {
                    let lpf = bands::tx_filter(self.cfg.filter_board, hz).unwrap_or(0);
                    let own = OcConfig {
                        rx_filter: oc::RxFilter::Manual,
                        rx_hpf: false,
                        rx_lpf: lpf,
                        bands: self.cfg.oc.bands.clone(),
                    };
                    oc::rx_code(self.cfg.filter_board, &own, hz, &f, None)
                }
                None => {
                    let s = self.sweep.as_ref().map_or(&self.spec, |x| &x.saved);
                    oc::rx_code(self.cfg.filter_board, &self.cfg.oc, s.freq_hz, &f, xvtr(&self.cfg, s).map(|x| x.rx_oc))
                }
            }
        };
        // (a diversity partner: the radio's filters, so the two hear through the same)
        let code = match self.rx_follow.as_ref() {
            Some((lead, board)) => oc::follow_code(code, self.cfg.filter_board, lead.lock().rx_oc, *board),
            None => code,
        };
        // (what the receive filters let through: the board can change with the code the same)
        let pass = oc::rx_passband(self.cfg.filter_board, code);
        if self.status.lock().rx_pass != pass {
            self.status.lock().rx_pass = pass;
        }
        if self.rx_oc == Some(code) {
            return;
        }
        let _ = self.writes.send((0x00, (code as u32) << 17));
        if self.rx_oc.is_some() {
            tracing::debug!("OC pins for receive: 0x{code:02x}");
        }
        self.rx_oc = Some(code);
        self.status.lock().rx_oc = code;
    }

    /// Where TX may be: inside the transverter's IF window while one is in use, else the band plan.
    fn allowed(&self, s: &TxSpec, lo: f64, hi: f64) -> bool {
        match xvtr(&self.cfg, s) {
            Some(x) => x.covers(lo, hi),
            None => bands::allowed(self.cfg.region, &self.cfg.country, lo, hi),
        }
    }

    /// The 4-bit drive, under a transverter's ceiling.
    fn drive4(&self) -> u8 {
        // (a tune bypassing the amplifier at full power: the radio's full drive)
        let d = if self.tune_full { 15 } else { self.spec.drive4 };
        xvtr(&self.cfg, &self.spec).map_or(d, |x| d.min(x.max_drive))
    }

    /// The PTT output follows transmit: as set, and not while a tune bypasses the amplifier.
    fn ptt_out_on(&self) -> bool {
        self.spec.ptt_out && !self.ptt_hold
    }

    /// A tune bypasses the amplifier: one fitted, and not set to tune through it.
    fn bypass_for_tune(&self) -> bool {
        self.cfg.amp_fitted && self.cfg.amp_tune != AmpTune::Through
    }

    /// The amplifier is in line (operate) over a link that answers: a tune that bypasses it waits for its standby.
    fn amp_in_line(&self) -> bool {
        let now = Instant::now();
        // (one that can't be put in standby over its link is bypassed by its key alone: nothing to wait for)
        self.amp.lock().as_ref().is_some_and(|a| {
            a.standby && a.fresh(now) && matches!(a.state, crate::amp::State::Operate | crate::amp::State::Transmitting)
        })
    }

    /// The amplifier bypassed for a tune (its key held off, standby asked of a link), at full power if so set.
    fn bypass_on(&mut self) {
        self.ptt_hold = true;
        self.ptt_release = None;
        self.tune_full = self.cfg.amp_tune == AmpTune::Bypass;
        self.status.lock().amp_bypass = true;
        self.write_spec();
    }

    /// And back, once the carrier is off: the drive as set at once; the key held off for `PTT_RELEASE` more (the
    /// gateware's carrier and its PTT hang gone, so an amplifier never keys on what's left of a full-power tune), then
    /// following transmit again, and a link putting it in operate again if it was.
    fn bypass_off(&mut self) {
        self.tune_full = false;
        self.write_spec();
        self.ptt_release = Some(Instant::now() + PTT_RELEASE);
    }

    /// The PTT output following transmit again, when it's due (or at once: a transmission about to key, which the
    /// gateware's own sequencing puts after the PTT output).
    fn release_step(&mut self, now: Instant) {
        if self.ptt_release.is_some_and(|t| now >= t) && matches!(self.phase, Phase::Idle) {
            self.release_now();
        }
    }

    fn release_now(&mut self) {
        if self.ptt_release.take().is_none() {
            return;
        }
        self.ptt_hold = false;
        self.status.lock().amp_bypass = false;
        if self.spec.ptt_out {
            let _ = self.writes.send(self.ctl(false, false, false, 0));
        }
        tracing::info!("ATU: the PTT output follows transmit again");
    }

    /// The PA: as set, never in loopback, and only if a transverter in use takes it.
    fn pa_on(&self) -> bool {
        self.spec.pa && !self.spec.loopback && xvtr(&self.cfg, &self.spec).is_none_or(|x| x.pa)
    }

    /// The I/O board's TX frequency (an amplifier's band) and antennas, when they change. (Antennas wait for
    /// key-up: relays.)
    fn write_io(&mut self) {
        if self.io.lock().is_none() {
            return;
        }
        // (a sweep: its band's first frequency, written before it keys, stays)
        if self.sweep.is_some() && !matches!(self.phase, Phase::Idle) {
            return;
        }
        let f = self.spec.freq_hz.round().max(0.0) as u64;
        let b = self.cfg.oc.bands.get(oc::band_name(self.spec.freq_hz)).copied().unwrap_or_default();
        let ant = ioboard::antennas(b.ant_rx.unwrap_or(1), b.ant_tx.unwrap_or(1));
        let (wf, wa) = self.io_written.unzip();
        if wf == Some(f) && wa == Some(ant) {
            return;
        }
        let keyed = !matches!(self.phase, Phase::Idle);
        if wf != Some(f) {
            for w in ioboard::tx_freq(f as f64) {
                let _ = self.writes.send(w);
            }
        }
        let ant_now = if wa != Some(ant) && !keyed {
            let _ = self.writes.send(ioboard::write(ioboard::reg::ANTENNA, ant));
            ant
        } else {
            wa.unwrap_or(0)
        };
        self.io_written = Some((f, ant_now));
    }

    fn atu_start(&mut self) {
        self.atu_begin(AtuWhy::Asked, None);
    }

    /// A tune: false if it didn't start (busy, refused, no tuner). `restore`: the spec to go back to after it.
    fn atu_begin(&mut self, why: AtuWhy, restore: Option<TxSpec>) -> bool {
        if self.atu.is_some() || !matches!(self.phase, Phase::Idle) {
            return false;
        }
        if let Some(r) = self.refusal() {
            self.status.lock().reason = Some(r);
            self.notify.notify_waiters();
            return false;
        }
        let how = match self.cfg.atu {
            AtuKind::None => {
                self.status.lock().reason = Some("this radio has no antenna tuner set (Radios → Antenna tuner)".into());
                self.notify.notify_waiters();
                return false;
            }
            AtuKind::Generic => AtuHow::Generic(atu::Settle::new(Instant::now())),
            AtuKind::IoBoard if self.io.lock().is_some() => AtuHow::Io,
            AtuKind::IoBoard => AtuHow::Ah4,
        };
        // An amplifier bypassed (as set): its key held off from here; one in operate over a link is put in standby
        // first, the carrier waiting for it.
        let bypass = self.bypass_for_tune();
        if bypass {
            self.bypass_on();
        }
        let waiting = (bypass && self.amp_in_line()).then(Instant::now);
        if waiting.is_none() && !self.atu_key(&how) {
            if bypass {
                self.bypass_off();
            }
            return false;
        }
        let via_io = matches!(how, AtuHow::Io);
        let which = match how {
            AtuHow::Io => "I/O board",
            AtuHow::Ah4 => "AH-4 port",
            AtuHow::Generic(_) => "generic",
        };
        self.atu = Some(AtuRun {
            start: Instant::now(),
            how,
            why,
            restore,
            rf: !via_io && waiting.is_none(),
            seen: false,
            bypass,
            waiting,
        });
        self.atu_band = Some(oc::band_name(self.spec.freq_hz));
        self.atu_due = None;
        let mut s = self.status.lock();
        s.atu_busy = true;
        s.atu_failed = false;
        s.atu_swr = None;
        s.atu = if waiting.is_some() { "putting the amplifier in standby".into() } else { atu_text(why, via_io) };
        drop(s);
        tracing::info!(
            "ATU tune ({which}, {why:?}) at {:.6} MHz{}",
            self.spec.freq_hz / 1e6,
            match (bypass, waiting.is_some()) {
                (false, _) => "",
                (true, false) => ", the amplifier bypassed",
                (true, true) => ", the amplifier bypassed: waiting for its standby",
            }
        );
        true
    }

    /// A tune's carrier, as its tuner wants it: false if it didn't start.
    fn atu_key(&mut self, how: &AtuHow) -> bool {
        match how {
            AtuHow::Generic(_) => {
                // The carrier at the tune level: the tuner tunes when it senses it.
                self.raise_trip();
                self.key(true);
                matches!(self.phase, Phase::Tune(_))
            }
            AtuHow::Io => {
                // The board's tuner asks for the carrier when it's ready.
                let _ = self.writes.send(ioboard::write(ioboard::reg::TUNER, ioboard::tuner::REQUEST_TUNE));
                true
            }
            AtuHow::Ah4 => {
                // The gateware holds RF off but in the tuner's window: the tuner enabled before the carrier is asked
                // for (the band's writes first, so key's own can't clear it).
                self.write_spec();
                let (a, d) = proto::tx_drive(self.drive4(), self.pa_on());
                let _ = self.writes.send((a, d | 1 << 20));
                self.raise_trip();
                self.key(true);
                if !matches!(self.phase, Phase::Tune(_)) {
                    let _ = self.writes.send((a, d));
                    return false;
                }
                true
            }
        }
    }

    /// What held back after a Pre-PTT tune that bypassed the amplifier: once it's in operate again (or it isn't
    /// answering, or `BYPASS_WAIT` has gone by).
    fn resume_step(&mut self, now: Instant) {
        let Some((since, _)) = &self.resume else { return };
        let back =
            self.amp.lock().as_ref().is_none_or(|a| !a.fresh(now) || matches!(a.state, crate::amp::State::Operate));
        if back || now.duration_since(*since) >= BYPASS_WAIT {
            if !back {
                tracing::info!("ATU: the amplifier isn't in operate again yet: transmitting anyway");
            }
            let (_, then) = self.resume.take().unwrap();
            self.command(then);
        }
    }

    /// Auto-tuning: whether a transmission at `hz` must wait for a tune first (Pre-PTT, an amateur band the tuner wasn't
    /// last tuned on; never off the bands, nor under a transverter: its output isn't the HL2's).
    fn atu_first(&self, hz: f64) -> bool {
        self.cfg.atu_auto == AtuAuto::PrePtt
            && oc::band_name(hz) != oc::GENERAL
            && self.cfg.atu != AtuKind::None
            && self.atu.is_none()
            && matches!(self.phase, Phase::Idle)
            && self.spec.xvtr.is_none()
            && self.atu_band.is_some_and(|b| b != oc::band_name(hz))
    }

    /// A Pre-PTT tune for a transmission at `hz`, if one is due: true if it started. Off the transmitter's band (a
    /// data transmission's or a program's own carrier), at `hz`, the spec back after it.
    fn atu_tune_at(&mut self, hz: f64, leased: bool) -> bool {
        if !self.atu_first(hz) {
            return false;
        }
        let restore = (oc::band_name(hz) != oc::band_name(self.spec.freq_hz)).then(|| self.spec.clone());
        if let Some(r) = &restore {
            self.set_spec(TxSpec { freq_hz: hz, ..r.clone() });
        }
        if self.atu_begin(AtuWhy::Before { leased }, restore.clone()) {
            return true;
        }
        if let Some(r) = restore {
            self.set_spec(r);
        }
        false
    }

    /// A Pre-PTT tune before `then` (at `hz`), which starts when the tune ends: true if the tune started.
    fn atu_before(&mut self, then: TxCmd, hz: f64, leased: bool) -> bool {
        if !self.atu_tune_at(hz, leased) {
            return false;
        }
        self.atu_then = Some(then);
        true
    }

    /// An instant tune once it's due: the transmitter free, the band still new.
    fn atu_auto_step(&mut self, now: Instant) {
        let Some(due) = self.atu_due else { return };
        if now < due {
            return;
        }
        self.atu_due = None;
        let band = oc::band_name(self.spec.freq_hz);
        let on_a_band = band != oc::GENERAL;
        if !(self.cfg.atu_auto == AtuAuto::Instant
            && self.cfg.atu != AtuKind::None
            && self.spec.xvtr.is_none()
            && on_a_band
            && self.atu_band != Some(band))
        {
            self.atu_due_from = None;
            return;
        }
        // (not yet: an amplifier still moving to the band (it follows the frequency as this does), the transmitter busy;
        // tried again shortly, up to AUTO_WAIT, and said why if it never could)
        let free = matches!(self.phase, Phase::Idle)
            && self.atu.is_none()
            && self.data.is_none()
            && self.ext.is_none()
            && self.sweep.is_none();
        let wait = if free { self.refusal() } else { Some(format!("the transmitter is busy ({})", self.phase_name())) };
        match wait {
            None => {
                self.atu_due_from = None;
                self.atu_begin(AtuWhy::Band, None);
            }
            Some(why) => {
                let from = *self.atu_due_from.get_or_insert(due);
                if now.duration_since(from) < atu::AUTO_WAIT {
                    self.atu_due = Some(now + atu::AUTO_RETRY);
                } else {
                    self.atu_due_from = None;
                    tracing::info!("ATU: no tune for the band change to {band}: {why}");
                    self.status.lock().atu = format!("not tuned for {band}: {why}");
                }
            }
        }
    }

    fn atu_step(&mut self, now: Instant) {
        // The carrier waiting for the amplifier's standby: once it's out of line, the tune proper; or given up.
        if let Some(since) = self.atu.as_ref().and_then(|a| a.waiting) {
            if self.amp_in_line() {
                if now.duration_since(since) >= BYPASS_WAIT {
                    self.atu_end("the amplifier didn't go to standby: not tuned");
                }
                return;
            }
            let mut a = self.atu.take().unwrap();
            if let AtuHow::Generic(g) = &mut a.how {
                *g = atu::Settle::new(now);
            }
            let keyed = self.atu_key(&a.how);
            let via_io = matches!(a.how, AtuHow::Io);
            (a.start, a.waiting, a.rf) = (now, None, !via_io);
            let why = a.why;
            self.atu = Some(a);
            if !keyed {
                return self.atu_end("the carrier was refused");
            }
            self.status.lock().atu = atu_text(why, via_io);
            tracing::info!(
                "ATU: the amplifier is in standby: tuning ({:.1} s)",
                now.duration_since(since).as_secs_f32()
            );
            return;
        }
        // The interlock: an amplifier that should be bypassed but says it's transmitting, or puts out power, stops the
        // tune at once (keyed some other way: RF sense, a footswitch, its own fault).
        let amp_now = self.amp.lock().clone();
        if self.atu.as_ref().is_some_and(|a| a.bypass && a.rf)
            && let Some(w) = amp_now.as_ref().filter(|x| x.fresh(now)).and_then(|x| {
                // (in standby its meter may read the radio's own power passing through: not keyed)
                let keyed = x.state == crate::amp::State::Transmitting
                    || (x.state == crate::amp::State::Operate && x.fwd_w > BYPASS_MAX_W);
                keyed.then(|| format!("{} ({:.0} W)", x.model, x.fwd_w))
            })
        {
            tracing::warn!("ATU: the amplifier {w} transmitted while bypassed for the tune: stopped");
            return self.atu_end("stopped: the amplifier transmitted while it should have been bypassed");
        }
        let Some(a) = self.atu.as_ref() else { return };
        let (el, via_io, rf, seen) = (now.duration_since(a.start), matches!(a.how, AtuHow::Io), a.rf, a.seen);
        // The carrier stopped some other way (the operator, a time-out, a protection trip).
        if rf && !matches!(self.phase, Phase::Tune(_)) {
            return self.atu_end("stopped");
        }
        if let AtuHow::Generic(g) = &a.how {
            let (max, limit) = (self.cfg.atu_max_s, self.cfg.atu_max_swr);
            let end = g.outcome(now, Duration::from_secs_f32(max), limit).map(|o| match o {
                atu::Outcome::Settled { swr, after } => {
                    format!("tuned: SWR {} ({:.1} s)", atu::swr_text(swr), after.as_secs_f32())
                }
                atu::Outcome::Unsettled { last: Some(swr), steady: true } => format!(
                    "no match in {max:.0} s: the SWR settled at {}, over the {} wanted",
                    atu::swr_text(swr),
                    atu::swr_text(limit)
                ),
                atu::Outcome::Unsettled { last: Some(swr), .. } => {
                    format!(
                        "gave up after {max:.0} s: the SWR didn't hold steady at {} or under for 2 s (last {})",
                        atu::swr_text(limit),
                        atu::swr_text(swr)
                    )
                }
                atu::Outcome::Unsettled { last: None, .. } => {
                    format!("gave up after {max:.0} s: no forward power to read the SWR by")
                }
            });
            if let Some(e) = end {
                self.atu_end(&e);
            }
            return;
        }
        let end: Option<String> = if via_io {
            let tuner = self.io.lock().filter(|s| s.answering(now)).map(|s| s.tuner);
            match tuner {
                Some(ioboard::tuner::REQUEST_RF) if !rf => {
                    self.atu.as_mut().unwrap().rf = true;
                    self.status.lock().atu = "tuning".into();
                    self.raise_trip();
                    self.key(true);
                    (!matches!(self.phase, Phase::Tune(_))).then(|| "the carrier was refused".into())
                }
                Some(t) if t >= ioboard::tuner::FAULT => Some(format!("the tuner reported fault 0x{t:02x}")),
                Some(ioboard::tuner::IDLE) if rf => Some("tuned".into()),
                None => Some("the I/O board stopped answering".into()),
                _ if el > ATU_IO => Some("timed out".into()),
                _ => None,
            }
        } else {
            let st = self.last_hls.as_ref().map_or(0, |h| h.atu);
            let seen = seen || st != 0;
            self.atu.as_mut().unwrap().seen = seen;
            match st {
                6 => Some("tuned".into()),
                7 => Some("the tuner failed (no match)".into()),
                _ if el > ATU_GATEWARE => Some(if seen {
                    "timed out".into()
                } else {
                    "done (this gateware doesn't report the tuner's result: check the SWR)".into()
                }),
                _ => None,
            }
        };
        if let Some(e) = end {
            self.atu_end(&e);
        }
    }

    fn atu_end(&mut self, how: &str) {
        let Some(a) = self.atu.take() else { return };
        let swr = match &a.how {
            AtuHow::Generic(g) => g.last(),
            _ => self.status.lock().swr,
        };
        match a.how {
            AtuHow::Io => drop(self.writes.send(ioboard::write(ioboard::reg::TUNER, ioboard::tuner::IDLE))),
            AtuHow::Ah4 => drop(self.writes.send(proto::tx_drive(self.drive4(), self.pa_on()))),
            AtuHow::Generic(_) => {}
        }
        if matches!(self.phase, Phase::Tune(_)) {
            self.unkey();
        }
        if let Some(spec) = a.restore {
            self.set_spec(spec);
        }
        // (the amplifier was in line: what waits for the tune waits for it to be in operate again too)
        let in_line_before = a.bypass && self.amp.lock().as_ref().is_some_and(|x| x.fresh(Instant::now()));
        if a.bypass {
            self.bypass_off();
        }
        {
            let mut s = self.status.lock();
            s.atu_busy = false;
            s.atu = how.into();
            // (failed: no match, a fault, given up, timed out; not tuned, stopped, nor an AH-4 that doesn't say)
            s.atu_failed = !(how.starts_with("tuned") || how == "stopped" || how.starts_with("done"));
            s.atu_swr = swr.filter(|s| s.is_finite()).map(|s| s.min(atu::INFINITE));
            // (a generic tuner's result has its time in it)
            if how.contains(" s)") || how.contains(" s:") {
                tracing::info!("ATU: {how}");
            } else {
                tracing::info!("ATU: {how} ({:.1} s)", a.start.elapsed().as_secs_f32());
            }
        }
        // (Pre-PTT: what waited for it, now, matched or not; "stopped" is the operator letting go, or the button)
        if let Some(then) = self.atu_then.take()
            && !how.starts_with("stopped")
        {
            if in_line_before {
                self.resume = Some((Instant::now(), then));
            } else {
                self.command(then);
            }
        }
    }

    /// The phase, for the log.
    fn phase_name(&self) -> &'static str {
        match &self.phase {
            Phase::Idle => "idle",
            Phase::Over(o) if o.ending => "an over ending",
            Phase::Over(_) => "an over",
            Phase::Tune(_) => "tuning",
        }
    }

    fn key(&mut self, tune: bool) {
        if !matches!(self.phase, Phase::Idle) {
            tracing::info!(
                "{} ignored: the transmitter is busy ({})",
                if tune { "Tune" } else { "PTT" },
                self.phase_name()
            );
            return;
        }
        // (SO2R: the transmitter taken on the board in the same step as the check, so the pair can't both key)
        // (RADE sends the station's callsign with each over: none, or one it can't send, and it doesn't key)
        let rade_call =
            (!tune && self.spec.rade && !self.spec.cw).then(|| rade::callsign(self.spec.rade_version, &self.spec.call));
        let rade_refused = match &rade_call {
            Some(Err(e)) => {
                Some(format!("RADE sends the station's callsign with each over: {e} (Station: the callsign)"))
            }
            _ => None,
        };
        if let Some(r) = rade_refused.or_else(|| self.refusal()).or_else(|| self.so2r.claim()) {
            let mut s = self.status.lock();
            s.reason = Some(r);
            drop(s);
            self.notify.notify_waiters();
            return;
        }
        // (anything but a tune bypassing the amplifier: its key follows transmit again first, as set)
        if !self.atu.as_ref().is_some_and(|a| a.bypass) {
            self.release_now();
        }
        self.write_spec();
        let now = Instant::now();
        self.keyed_at = Some(now);
        // (the band transmitted on: the tuner's, as far as auto-tuning knows; never off the bands or a transverter's)
        let band = oc::band_name(self.spec.freq_hz);
        if band != oc::GENERAL && self.spec.xvtr.is_none() {
            self.atu_band = Some(band);
        }
        let mode = if tune {
            "Tune".to_string()
        } else if self.spec.cw {
            "CW".to_string()
        } else {
            let m = match self.spec.params.mode {
                TxMode::Usb => "USB",
                TxMode::Lsb => "LSB",
                TxMode::DigU => "DIGU",
                TxMode::DigL => "DIGL",
                TxMode::Am => "AM",
                TxMode::Fm => "FM",
            };
            // (V1 as it always was; V2 by FreeDV's name for it)
            let m = match (self.spec.rade, self.spec.rade_version) {
                (false, _) => m,
                (true, rade::Version::V1) => "RADE",
                (true, rade::Version::V2) => "RADEV2",
            };
            if self.spec.test.is_some() { format!("{m} test signal") } else { m.to_string() }
        };
        self.log = OverLog::new(OverRecord {
            start_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as i64),
            radio: self.radio.clone(),
            freq_hz: self.spec.freq_hz,
            mode,
            drive4: self.drive4(),
            drive_db: self.spec.drive_db,
            ps: self.pd.table.lock().is_some(),
            ..Default::default()
        });
        self.spectrum.reset();
        self.aspec_sent.reset();
        self.mon_sent.clear();
        self.last_renew = now;
        self.backoff_db = 0.0;
        self.swr_over_since = None;
        self.keyed_flag.store(true, Ordering::Release);
        self.mute_flag.store(self.spec.rx_mute && !self.spec.loopback, Ordering::Release);
        let amp = if tune { self.tune_amp() } else { 0 };
        self.tune_amp_sent = amp;
        if self.cw_trim > 0 {
            self.cw_trim = 0;
            let _ = self.writes.send(proto::tx_drive(self.drive4(), self.pa_on()));
        }
        // (the trip a tune raised back first, for anything but an ATU's tune, which raised it just now)
        if !tune {
            self.restore_trip();
        }
        // TX allowed (and faults cleared), loopback as set; tune on with its amplitude.
        // (behind the band's writes; dropped if an unkey or a cut comes first. A new epoch for each key: the burst
        // waits for this one's acknowledgement, never an earlier key's.)
        self.gate.epoch.fetch_add(1, Ordering::SeqCst);
        self.gate.on.store(self.ctl(true, true, tune, amp).1, Ordering::SeqCst);
        let _ = self.writes.send((crate::KEY_ON, self.gate.epoch.load(Ordering::SeqCst)));
        self.lpbk_set = self.spec.loopback;
        {
            let mut s = self.status.lock();
            s.reason = None;
            s.warning = None;
            s.starved = 0;
        }
        if tune {
            self.phase = Phase::Tune(now);
            self.status.lock().tune = true;
        } else {
            self.chain.start();
            self.tone_phase = [0.0; 2];
            self.tone_made = 0;
            self.mic.clear();
            self.iq.clear();
            self.modem.clear();
            self.rade_speech.clear();
            // (RADE: the encoder ready, the speech of an over cut short dropped, the callsign its end sends)
            if let Some(Ok(call)) = &rade_call {
                // (the version changed since the last: a new encoder, the old one's thread ends with its channel)
                if self.rade.as_ref().is_some_and(|r| r.version != self.spec.rade_version) {
                    self.rade = None;
                }
                if self.rade.is_none() {
                    self.rade = crate::radetx::Worker::new(self.spec.rade_version);
                }
                if let Some(r) = self.rade.as_mut() {
                    r.start(call);
                }
                self.log.rec.text = call.clone();
            }
            self.burst = self.burst.wrapping_add(1);
            if Some(self.burst) == self.radio_burst {
                self.burst = self.burst.wrapping_add(1);
            }
            let cw = self.spec.cw.then(|| CwOver {
                edges: VecDeque::new(),
                key: false,
                last_up: 0,
                offset: None,
                text: VecDeque::new(),
                next_free: 0,
            });
            let t0 = cw.as_ref().map(|_| now);
            self.phase = Phase::Over(Over {
                start: now,
                t0,
                trim: 0.0,
                sent: 0,
                index: 0,
                ending: false,
                skip: 0,
                cw,
                rec: Recovery::default(),
            });
            self.status.lock().ptt = true;
        }
        tracing::info!(
            "TX {} at {:.6} MHz ({})",
            if tune { "tune" } else { "on" },
            self.spec.freq_hz / 1e6,
            self.radio
        );
        let s = &self.spec;
        self.status.lock().on_air = Some(OnAir {
            freq_hz: s.freq_hz,
            drive4: s.drive4,
            mode: s.params.mode,
            low_hz: s.params.low_hz,
            high_hz: s.params.high_hz,
            cw: s.cw,
        });
    }

    /// A CW over, started if needed: false if TX was refused.
    fn cw_over(&mut self) -> bool {
        if !self.spec.cw {
            tracing::info!("the key ignored: the transmitter isn't in CW");
            self.status.lock().reason = Some("The key does nothing: the transmitter isn't in CW".into());
            self.notify.notify_waiters();
            return false;
        }
        match &self.phase {
            Phase::Over(o) if o.cw.is_some() && !o.ending => {}
            Phase::Idle => {
                self.key(false);
                if !matches!(&self.phase, Phase::Over(o) if o.cw.is_some()) {
                    return false;
                }
            }
            _ => return false,
        }
        self.last_renew = Instant::now();
        true
    }

    fn cw_key(&mut self, down: bool, client_ms: f64) {
        if !down && !matches!(&self.phase, Phase::Over(o) if o.cw.is_some()) {
            return;
        }
        if !self.cw_over() {
            return;
        }
        let lead = self.spec.cw_cfg.lead_ms as f64 * 48.0;
        let Phase::Over(o) = &mut self.phase else { return };
        let c = o.cw.as_mut().unwrap();
        let earliest = o.index as u64 + 360;
        let off = *c.offset.get_or_insert(earliest as f64 + lead - client_ms * 48.0);
        let mut at = client_ms * 48.0 + off;
        // Late (the network held it beyond the lead): the rest of the over shifts; an element is never shortened.
        if at < earliest as f64 {
            c.offset = Some(off + earliest as f64 - at);
            at = earliest as f64;
        }
        let at = (at.round() as u64).max(c.edges.back().map_or(0, |e| e.0)).max(c.next_free);
        c.edges.push_back((at, down));
    }

    fn cw_text(&mut self, t: &str, wpm: f32) {
        if t.is_empty() || !self.cw_over() {
            return;
        }
        let Phase::Over(o) = &mut self.phase else { return };
        let wpm = if wpm > 0.0 { wpm.clamp(5.0, 60.0) } else { 0.0 };
        o.cw.as_mut().unwrap().text.extend(t.chars().map(|c| (c, wpm)));
    }

    /// Text into key edges, up to half a second ahead of what's sent; each run of text at its own speed.
    fn cw_schedule(&mut self) {
        let set = self.spec.cw_cfg.wpm;
        let lead = self.spec.cw_cfg.lead_ms as u64 * 48;
        let Phase::Over(o) = &mut self.phase else { return };
        let Some(c) = &mut o.cw else { return };
        let now_s = o.index as u64;
        while !c.text.is_empty() && c.next_free < now_s + 24_000 {
            let start = c.next_free.max(now_s + lead).max(c.edges.back().map_or(0, |e| e.0));
            let w = c.text.front().map_or(0.0, |x| x.1);
            let wpm = if w > 0.0 { w } else { set };
            let t: Vec<char> = c.text.iter().take(64).take_while(|x| x.1 == w).map(|x| x.0).collect();
            let (runs, used) = crate::cw::next(&t, wpm);
            c.text.drain(..used);
            let mut s = start;
            for (down, n) in runs {
                c.edges.push_back((s, down));
                s += n;
            }
            c.next_free = s;
        }
    }

    fn unkey(&mut self) {
        match &mut self.phase {
            Phase::Tune(_) => {
                let off = self.ctl(true, false, false, 0).1;
                self.stale_on(off);
                let _ = self.sender.command(0x34, off);
                self.phase = Phase::Idle;
                self.ended("tune off");
            }
            // (a sweep's: the carrier faded out, what was queued of it dropped)
            Phase::Over(o) if !o.ending && self.sweep.is_some() => {
                o.ending = true;
                if o.t0.is_none() {
                    o.t0 = Some(Instant::now());
                }
                let x = self.sweep.as_mut().unwrap();
                x.stage = SweepStage::Ending;
                let on = x.made.saturating_sub(self.iq.len()) > SWEEP_SILENCE;
                self.iq.clear();
                for i in 0..dsp::tx::RAMP {
                    self.iq.push_back(Complex32::new(if on { fade(i, dsp::tx::RAMP) } else { 0.0 }, 0.0));
                }
            }
            // (a program's: what it sent goes out, then a 5 ms fade carrying on from its last samples (as they were
            // turning), so it ends smoothly however little was queued; there is no chain to flush)
            Phase::Over(o) if !o.ending && self.ext.is_some() => {
                o.ending = true;
                if o.t0.is_none() {
                    o.t0 = Some(Instant::now());
                }
                let [a, b] = self.ext.as_ref().unwrap().last;
                let r = b * a.conj();
                let r = if r.norm() > 0.0 { r / r.norm() } else { Complex32::new(1.0, 0.0) };
                let mut z = b;
                for i in 0..dsp::tx::RAMP {
                    z *= r;
                    self.iq.push_back(z * fade(i, dsp::tx::RAMP));
                }
            }
            // (RADE's: the speech in hand completed into a last modem frame, then the end-of-over frame with the
            // callsign and a little silence, all sent before the burst ends: 150–330 ms after the release, the lease
            // not needed for it; a cut or the time-out stops at once, with none)
            Phase::Over(o) if !o.ending && o.cw.is_none() && self.spec.rade && !self.spec.cw => {
                o.ending = true;
                if o.t0.is_none() {
                    o.t0 = Some(Instant::now());
                }
                let pad = (BLOCK - self.mic.len() % BLOCK) % BLOCK;
                self.mic.extend(std::iter::repeat_n(0.0, pad));
                self.run_chain();
                // (the rest when the encoder has it: `rade_end`; the burst doesn't end before)
                match self.rade.as_mut() {
                    Some(r) => r.finish(),
                    None => self.rade_end(Vec::new()),
                }
                self.status.lock().ptt = false;
            }
            Phase::Over(o) if !o.ending && o.cw.is_none() => {
                o.ending = true;
                if o.t0.is_none() {
                    o.t0 = Some(Instant::now());
                }
                // Whatever mic audio is left goes out, then the filters' tail (the chain's delay), then a 5 ms
                // fade: nothing said is cut. The silence fed through to flush the chain comes in whole blocks; the
                // I/Q past the fade is dropped, so the carrier ends as soon as the audio has.
                let end_at = self.iq.len() + self.mic.len() + self.chain.delay();
                let pad = (BLOCK - self.mic.len() % BLOCK) % BLOCK;
                self.mic.extend(std::iter::repeat_n(0.0, pad));
                let tail = self.chain.delay().div_ceil(BLOCK) + 1;
                self.mic.extend(std::iter::repeat_n(0.0, tail * BLOCK));
                self.run_chain();
                if self.iq.len() >= end_at + dsp::tx::RAMP {
                    self.iq.truncate(end_at + dsp::tx::RAMP);
                    for (i, z) in self.iq.range_mut(end_at..).enumerate() {
                        *z *= fade(i, dsp::tx::RAMP);
                    }
                } else {
                    // (not enough flushed to fade in: the chain's own end ramp, as before)
                    self.chain.end();
                    self.mic.extend(std::iter::repeat_n(0.0, BLOCK));
                    self.run_chain();
                }
                self.status.lock().ptt = false;
            }
            _ => {}
        }
    }

    /// An "on" still queued is dropped; one on its way is followed by `off`.
    fn stale_on(&self, off: u32) {
        self.gate.off.store(off, Ordering::SeqCst);
        self.gate.epoch.fetch_add(1, Ordering::SeqCst);
    }

    /// `0x34` with this spec's loopback and PTT-output bits.
    fn ctl(&self, allowed: bool, clear: bool, tune: bool, amp: u16) -> (u8, u32) {
        let (a, v) = proto::tx_control(allowed, clear, self.spec.loopback && allowed, tune, amp);
        (a, v | (!self.ptt_out_on() as u32) << 6)
    }

    /// The tune carrier's amplitude (0x34): the drive, the back-off, the band's trim and the tune level.
    fn tune_amp(&self) -> u16 {
        if self.tune_full && self.sweep.is_none() {
            // (full power: the back-off and the band's trim still count, not the drive's level nor the tune level)
            return (65_535.0 * 10f32.powf((self.backoff_db + self.cal().drive_db.min(0.0)) / 20.0)) as u16;
        }
        (65_535.0 * self.drive_lin() * 10f32.powf(self.spec.tune_db.min(0.0) / 20.0)) as u16
    }

    fn drive_lin(&self) -> f32 {
        if let Some(x) = &self.sweep {
            return 10f32.powf(x.level_db.min(sweep::MAX_DB) / 20.0);
        }
        10f32.powf((self.spec.drive_db.min(0.0) + self.backoff_db + self.cal().drive_db.min(0.0)) / 20.0)
    }

    /// This band's power calibration (none under a transverter: its output isn't the HL2's PA).
    fn cal(&self) -> BandCal {
        if xvtr(&self.cfg, &self.spec).is_some() {
            return BandCal::default();
        }
        self.cfg.power_cal.get(oc::band_name(self.spec.freq_hz)).copied().unwrap_or_default()
    }

    /// Mic blocks to I/Q (the gateware's sideband convention: conjugate).
    fn run_chain(&mut self) {
        let mut block = [0f32; BLOCK];
        if self.spec.rade && !self.spec.cw {
            // RADE: the microphone into the encoder, 20 ms at a time; its modem audio (a frame each 120 ms) through
            // the chain.
            if self.rade.as_ref().is_some_and(|r| r.version != self.spec.rade_version) {
                self.rade = None;
            }
            if self.rade.is_none() {
                self.rade = crate::radetx::Worker::new(self.spec.rade_version);
                if self.rade.is_none() {
                    tracing::error!("RADE's encoder couldn't start (no memory)");
                    self.mic.clear();
                    return;
                }
            }
            while self.mic.len() >= BLOCK {
                for (b, v) in block.iter_mut().zip(self.mic.drain(..BLOCK)) {
                    *b = v;
                }
                // (the microphone's spectrum: after the mic gain, as in voice)
                let g = 10f32.powf(self.spec.params.mic_gain_db.clamp(-20.0, 40.0) / 20.0);
                let pre: Vec<f32> = block.iter().map(|v| v * g).collect();
                self.aspec_in.feed(&pre, Instant::now());
                let Some(r) = self.rade.as_mut() else { break };
                r.push(&block, &self.spec.params, self.spec.test.is_none());
            }
            self.rade_take();
            return;
        }
        while self.mic.len() >= BLOCK {
            for (b, v) in block.iter_mut().zip(self.mic.drain(..BLOCK)) {
                *b = v;
            }
            self.chain_block(&block, None);
        }
    }

    /// One block through the chain, its I/Q queued (`front`: RADE's microphone meters, the block its modem audio).
    fn chain_block(&mut self, block: &[f32; BLOCK], front: Option<&crate::radetx::FrontMeters>) {
        let mut out = Vec::with_capacity(BLOCK);
        out.clear();
        if front.is_none() {
            self.chain.voice_match_mic(self.spec.test.is_none());
            // (before the processing: after the mic gain, the chain's first step, for its spectrum)
            let g = 10f32.powf(self.chain.params().mic_gain_db.clamp(-20.0, 40.0) / 20.0);
            let pre: Vec<f32> = block.iter().map(|v| v * g).collect();
            self.aspec_in.feed(&pre, Instant::now());
        } else {
            // (RADE: the modem signal isn't anyone's voice)
            self.chain.voice_match_mic(false);
        }
        let mut m = self.chain.process(block, &mut out);
        // (a data transmission through FM: its level is the carrier's)
        if self.data_keyed()
            && let Some((_, g)) = self.data.as_ref().map(|d| data_gains(&d.req)).filter(|g| g.1 < 1.0)
        {
            out.iter_mut().for_each(|z| *z *= g);
            (m.out_dbfs, m.out_pow) = (m.out_dbfs + 20.0 * g.log10(), m.out_pow * g * g);
        }
        // (RADE: the microphone's meters are its front's, before the encoder)
        if let Some(f) = front {
            (m.mic_dbfs, m.nr_db, m.nr_voice, m.eq_dbfs, m.leveller_db) =
                (f.mic_dbfs, f.nr.reduction_db, f.nr.voice, f.eq_dbfs, f.lev_db);
        }
        if let Some(t) = self.keyed_at {
            self.log.chain(t.elapsed().as_millis() as u64, &m);
        }
        // Held between status messages (each block's highest level and deepest reduction), so a 20 ms peak
        // between two of them isn't lost.
        {
            let mut st = self.status.lock();
            if st.meters_read {
                st.meters = m;
                st.meters_read = false;
            } else {
                st.meters.merge(&m);
            }
            st.cfc_gains = self.chain.cfc_gains_db().map_or(vec![], |g| g.to_vec());
            st.voice_match = self.chain.voice_match();
        }
        // (demodulated as the monitor hears it, always: its spectrum goes in the status; the audio to a monitor
        // listening)
        let mut a = self.mon.run(self.chain.params(), &out);
        self.aspec.feed(&a, Instant::now());
        // (RADE: the monitor hears the speech that went to the encoder, not the modem; the end of the over, silence)
        if self.spec.rade && !self.spec.cw {
            let n = self.rade_speech.len().min(a.len());
            a.fill(0.0);
            for (d, s) in a.iter_mut().zip(self.rade_speech.drain(..n)) {
                *d = s;
            }
        }
        to_monitor(&mut self.monitor.lock(), &a);
        self.iq.extend(out.iter().map(|z| z.conj()));
    }

    /// RADE: what the encoder has made, through the chain (never waiting for it); the end of the over when it's back.
    fn rade_take(&mut self) {
        let Some(r) = self.rade.as_mut() else { return };
        let mut end = None;
        while let Some(d) = r.take() {
            match d {
                crate::radetx::Done::Audio(a, _, s) => {
                    self.modem.extend(a.iter().map(|v| v * RADE_AMP));
                    // (a few blocks at most: the monitor takes one a chain block)
                    self.rade_speech.extend(s.iter());
                    let over = self.rade_speech.len().saturating_sub(RADE_SPEECH_MAX);
                    self.rade_speech.drain(..over);
                }
                crate::radetx::Done::Finished(a) => end = Some(a),
            }
        }
        let front = r.front;
        // (through the chain a block at a time as the radio takes it, 60 ms ready ahead: a frame's six blocks in one
        // turn held the loop up ~12 ms on a Raspberry Pi 4; while rehearsing, as it comes)
        let over = matches!(self.phase, Phase::Over(_)) && !self.rehearsing();
        let mut block = [0f32; BLOCK];
        while self.modem.len() >= BLOCK && (!over || self.iq.len() < RADE_READY) {
            for (b, v) in block.iter_mut().zip(self.modem.drain(..BLOCK)) {
                *b = v;
            }
            self.chain_block(&block, front.as_ref());
            if over {
                break;
            }
        }
        if let Some(a) = end {
            self.rade_end(a);
        }
        // (rehearsing: for the monitor only; nothing over: nothing to send)
        if self.rehearsing() || matches!(self.phase, Phase::Idle) {
            self.iq.clear();
        }
    }

    /// RADE's over ends: the last frame and the end-of-over frame (`last`), 20 ms of silence, the chain's tail and
    /// its 5 ms fade, as a voice over's.
    fn rade_end(&mut self, last: Vec<f32>) {
        self.modem.extend(last.iter().map(|v| v * RADE_AMP));
        self.modem.extend(std::iter::repeat_n(0.0, RADE_TAIL));
        let end_at = self.iq.len() + self.modem.len() + self.chain.delay();
        let pad = (BLOCK - self.modem.len() % BLOCK) % BLOCK;
        self.modem.extend(std::iter::repeat_n(0.0, pad));
        let tail = self.chain.delay().div_ceil(BLOCK) + 1;
        self.modem.extend(std::iter::repeat_n(0.0, tail * BLOCK));
        let mut block = [0f32; BLOCK];
        while self.modem.len() >= BLOCK {
            for (b, v) in block.iter_mut().zip(self.modem.drain(..BLOCK)) {
                *b = v;
            }
            self.chain_block(&block, None);
        }
        if self.iq.len() >= end_at + dsp::tx::RAMP {
            self.iq.truncate(end_at + dsp::tx::RAMP);
            for (i, z) in self.iq.range_mut(end_at..).enumerate() {
                *z *= fade(i, dsp::tx::RAMP);
            }
        }
    }

    /// Rehearsing and not transmitting: the chain runs for the monitor only.
    fn rehearsing(&self) -> bool {
        self.rehearse && matches!(self.phase, Phase::Idle)
    }

    /// The test signal into the chain while rehearsing, in real time (the I/Q goes nowhere).
    fn rehearse_test(&mut self, now: Instant) {
        if !self.rehearsing() || self.spec.test.is_none() || self.spec.cw {
            self.reh_gen = None;
            return;
        }
        if self.chain.ended() {
            self.chain.start();
        }
        let (t0, made) = *self.reh_gen.get_or_insert((now, 0));
        let due = (now.duration_since(t0).as_secs_f64() * 48_000.0) as u64 + 2 * BLOCK as u64;
        let mut n = made;
        while n < due {
            self.tone_block();
            self.run_chain();
            self.iq.clear();
            n += BLOCK as u64;
        }
        self.reh_gen = Some((t0, n));
    }

    /// One block of the test signal into `mic`.
    fn tone_block(&mut self) {
        let Some(t) = self.spec.test.as_ref() else { return };
        let tones: Vec<f32> = std::iter::once(t.f1).chain(t.f2).map(|f| f.clamp(20.0, 10_000.0)).collect();
        // 0 dB: full drive, as a mic peaking at the chain's nominal −6 dBFS.
        let amp = 10f32.powf((t.level_db.min(0.0) - 6.0) / 20.0) / tones.len() as f32;
        for _ in 0..BLOCK {
            let mut v = 0.0;
            for (i, f) in tones.iter().enumerate() {
                let g = if i == 0 { 1.0 } else { second_tone_gain(self.tone_made) };
                v += g * amp * (self.tone_phase[i] * std::f64::consts::TAU).sin() as f32;
                self.tone_phase[i] = (self.tone_phase[i] + *f as f64 / 48_000.0).fract();
            }
            self.tone_made = self.tone_made.saturating_add(1);
            self.mic.push_back(v);
        }
    }

    /// The test signal: kept 100–200 ms ahead of what's sent.
    fn generate(&mut self, now: Instant) {
        if self.spec.test.is_none() {
            return;
        }
        let Phase::Over(o) = &mut self.phase else { return };
        if o.ending || o.cw.is_some() {
            return;
        }
        // (RADE: the test signal is speech to its encoder, so it has the microphone's lead, and what's with the
        // encoder counts: its modem audio comes back later, on its own thread)
        let rade = self.spec.rade && !self.spec.cw;
        if o.t0.is_none() {
            o.t0 = Some(now + JITTER + if rade { rade_lead(self.spec.rade_version) } else { Duration::ZERO });
        }
        let ahead = if rade { 4_800 + (rade_lead(self.spec.rade_version).as_millis() as usize) * 48 } else { 4_800 };
        let held = |s: &Self| s.iq.len() + s.mic.len() + s.modem.len() + s.rade.as_ref().map_or(0, |r| r.in_flight);
        while held(self) < ahead {
            self.tone_block();
            self.run_chain();
            if rade && self.rade.is_none() {
                break;
            }
        }
    }

    /// RADE: the modem never pauses (a gap costs the far end its sync), so what's due to be sent is made in time:
    /// a microphone block that hasn't come by then goes into the encoder as silence (only that speech is lost), and
    /// as much of the microphone's audio is dropped when it comes, so the delay doesn't grow (`TxCmd::Audio`).
    fn rade_fill(&mut self, now: Instant) {
        if !self.spec.rade || self.spec.cw || self.spec.test.is_some() || self.data_keyed() {
            return;
        }
        let Phase::Over(o) = &self.phase else { return };
        let Some(t0) = o.t0 else { return };
        if o.ending || o.cw.is_some() || now + Duration::from_millis(30) < t0 {
            return;
        }
        // (what `pace` sends by the next turns, a datagram and a block ahead)
        let elapsed = now.saturating_duration_since(t0).as_secs_f64() - o.trim;
        let due = (elapsed.max(0.0) * 48_000.0) as u64 + 360 + BLOCK as u64;
        let sent = o.sent;
        let mut filled = 0u64;
        // (at most a modem frame and a half at a turn: an encoder that couldn't start makes nothing)
        for _ in 0..9 {
            let flight = self.rade.as_ref().map_or(0, |r| r.in_flight);
            if sent + ((self.iq.len() + self.modem.len() + flight) as u64) >= due || self.rade.is_none() && filled > 0 {
                break;
            }
            if self.mic.len() < BLOCK {
                let k = BLOCK - self.mic.len();
                self.mic.extend(std::iter::repeat_n(0.0, k));
                filled += k as u64;
            }
            self.run_chain();
        }
        if filled > 0 {
            self.status.lock().starved += filled;
        }
    }

    /// Send what's due.
    fn pace(&mut self, now: Instant) {
        if let Phase::Over(o) = &self.phase
            && tracing::enabled!(tracing::Level::TRACE)
            && now >= self.trace_at
        {
            self.trace_at = now + Duration::from_millis(250);
            let h = self.last_hls.as_ref();
            tracing::trace!(
                "pace: sent {} idx {} iq {} mic {} trim {:+.4} | radio {:?} fifo {} seq {} (ours {}) late {} zf {} | hls age {} ms",
                o.sent,
                o.index,
                self.iq.len(),
                self.mic.len(),
                o.trim,
                h.map(|h| h.state),
                h.map_or(0, |h| h.fifo),
                h.map_or(0, |h| h.seq),
                self.seq,
                h.map_or(0, |h| h.late),
                h.map_or(0, |h| h.zero_filled),
                now.duration_since(self.last_hls_at).as_millis()
            );
        }
        let scale = 32_767.0 * self.drive_lin();
        let gate_open = self.gate.open();
        let data = self.data_keyed();
        // (RADE's end on its way from the encoder: the burst goes on until it's sent)
        let finishing = self.rade.as_ref().is_some_and(|r| r.finishing);
        let prev_ending = self.radio_ending.is_some_and(|t| now < t + RADIO_ENDING_MAX);
        let Phase::Over(o) = &mut self.phase else { return };
        let Some(t0) = o.t0 else { return };
        // Nothing before the burst's start, nor before the radio has TX allowed (it would drop the burst).
        if now < t0 || !gate_open {
            return;
        }
        // (tests: this loop held up just as the burst's first datagram is due)
        #[cfg(test)]
        let now = if o.sent == 0 { test_stall(&STALL_DUE_US, now) } else { now };
        // An over keyed again just after the last ended (CW's break-in run out then a key-down, VOX, PTT): its first
        // datagram waits until the radio is idle. Sent at once, the radio holds it while it ends the last burst, then
        // sequences (relays, `rf_delay`), and the samples coming meanwhile overfill its FIFO: overflow, gap, then an
        // underrun that ended the over (seen on .67 with a CW re-key 60 ms after an over, and with VOX). Started late,
        // the timeline starts from then (below): CW's elements keep their length, voice starts that much later,
        // data keeps its time.
        if o.sent == 0 && prev_ending {
            return;
        }
        if o.sent == 0 && now > t0 {
            // The first datagram later than the burst's start, by any amount (the radio's "on" came late, or this
            // loop was: a Pi 4 under load leaves it waiting 10 to 15 ms now and then): start from now, not with a
            // rush of what's overdue. The radio sequences from the first datagram's arrival, so what was overdue
            // would be in its FIFO on top of `rf_delay`'s worth when it keys; it had 5 ms of room (2,040 samples,
            // 1,800 waiting), so a first datagram 5 ms late or more overfilled it: overflow, gap, then every later
            // datagram past its end too, until it had been dry for 200 ms and unkeyed (underrun; seen on rpi4).
            // A data transmission keeps its time: what's overdue is skipped, as a late start is.
            let late = now - t0;
            if late > Duration::from_millis(20) {
                tracing::debug!("TX allowed {:.0} ms after the burst's start", late.as_secs_f64() * 1e3);
            }
            o.t0 = Some(now);
            if data {
                drop_queued(&mut self.iq, &mut self.mic, (late.as_secs_f64() * 48_000.0) as u64);
            }
        }
        let Some(t0) = o.t0 else { return };
        let elapsed = now.saturating_duration_since(t0).as_secs_f64() - o.trim;
        let mut due = (elapsed * 48_000.0) as u64 + 360;
        let mut caught_up = false;
        // Held up longer than the radio's FIFO lasts (a busy computer can pause every process for tens of ms): the
        // ring ran dry, and the gateware faded out and stopped reading, keyed still, until samples came; it goes on
        // from where it stopped, so the rest of the over is later by the time it was dry. The timeline moves by that
        // much (sending all that's overdue would overflow the ring) and as much of the source is dropped, so the
        // delay doesn't grow and a data transmission keeps its time: from the queue for data and the test tone
        // (made ahead from their position), from the mic audio said meanwhile for voice (it arrives after this: see
        // `TxCmd::Audio`). CW plays the rest of the over later instead, as for a key event the network held up.
        if o.sent > 0
            && let Some(dry) = ran_dry(due, o.sent)
        {
            o.t0 = Some(t0 + Duration::from_secs_f64(dry as f64 / 48_000.0));
            due -= dry;
            caught_up = true;
            if o.cw.is_none() {
                o.skip += dry;
            }
            // (the gateware ends a burst its FIFO has been dry for 200 ms: `hls1` then ends the over)
            tracing::warn!(
                "held up {:.0} ms: the radio's FIFO ran dry for about {:.0} ms ({})",
                (due + dry - o.sent) as f64 / 48.0,
                dry as f64 / 48.0,
                if dry < 190 * 48 {
                    "faded out and back in, still keyed"
                } else {
                    "the radio ends a burst after 200 ms"
                }
            );
        }
        if o.skip > 0 && (data || self.spec.test.is_some()) {
            o.skip -= drop_queued(&mut self.iq, &mut self.mic, o.skip);
        }
        // After an overflow, what the radio may not have kept goes again first, at the timeline's pace (`recover`).
        while o.sent + 360 <= due
            && let Some(mut d) = o.rec.resend.pop_front()
        {
            d[4..8].copy_from_slice(&self.seq.to_le_bytes());
            let _ = self.sender.data(&d);
            let n = u16::from_le_bytes([d[20], d[21]]) as u32;
            o.rec.sent(self.seq, o.index, &d);
            self.seq = self.seq.wrapping_add(1);
            o.index += n;
            o.sent += 360;
        }
        if !o.rec.resend.is_empty() {
            return;
        }
        if o.cw.is_some() {
            let hang = self.spec.cw_cfg.hang_ms as u64 * 48;
            while o.sent + 360 <= due {
                let c = o.cw.as_mut().unwrap();
                let mut keys = [false; 360];
                for (j, k) in keys.iter_mut().enumerate() {
                    let at = o.index as u64 + j as u64;
                    while let Some(&(s, d)) = c.edges.front() {
                        if s > at {
                            break;
                        }
                        if c.key && !d {
                            c.last_up = s;
                        }
                        c.key = d;
                        c.edges.pop_front();
                    }
                    *k = c.key;
                }
                let end = o.index as u64 + 360;
                let idle = !c.key && c.edges.is_empty() && c.text.is_empty();
                let last = idle && (o.ending || end >= c.last_up.max(c.next_free) + hang);
                let flags = proto::hlt1::KEY | if last { proto::hlt1::LAST } else { 0 };
                proto::hlt1::cw(&mut self.dgram, self.seq, o.index, 0, flags, self.burst, &keys);
                let _ = self.sender.data(&self.dgram);
                o.rec.sent(self.seq, o.index, &self.dgram);
                self.seq = self.seq.wrapping_add(1);
                o.index += 360;
                o.sent += 360;
                if o.sent == 360 {
                    o.t0 = Some(first_sent());
                }
                if last {
                    self.phase = Phase::Idle;
                    self.ended("CW over");
                    return;
                }
            }
            return;
        }
        // PureSignal: the correction (if on) on the I/Q at the DAC's scale, in RF orientation (the queue holds it
        // conjugated, as the radio takes it); what goes out is kept for the learning.
        let drive = scale / 32_767.0;
        // (scaled so the corrected peak is full scale: the amplifier's most, linear; see `full_scale`)
        // (a sweep's carrier goes as it is, and nothing is learnt from it)
        let sweeping = self.sweep.is_some();
        let pd = self.pd.table.lock().clone().filter(|_| !sweeping).map(|p| {
            let k = p.full_scale();
            (p, k)
        });
        // (more than half a dB down, or corrected: the as-sent spectrum isn't the output's)
        self.sent_differs = drive < 0.944 || pd.is_some();
        if o.sent == 0 {
            self.pd.sent.lock().clear();
        }
        while o.sent + 360 <= due {
            let n = 360usize;
            self.pairs.clear();
            let mut starved = 0;
            let mut sent = self.pd.sent.lock();
            for _ in 0..n {
                let z = match self.iq.pop_front() {
                    Some(z) => z,
                    None => {
                        if o.ending && !finishing {
                            break;
                        }
                        starved += 1;
                        Complex32::default()
                    }
                };
                let x = z.conj() * drive;
                let u = pd.as_ref().map_or(x, |(p, k)| p.apply(x * *k));
                if !sweeping {
                    sent.push_back(u);
                }
                self.sent_now.push(u);
                let w = u.conj() * 32_767.0;
                self.pairs.push((
                    w.re.round().clamp(-32_767.0, 32_767.0) as i16,
                    w.im.round().clamp(-32_767.0, 32_767.0) as i16,
                ));
            }
            let excess = sent.len().saturating_sub(PD_KEEP);
            sent.drain(..excess);
            drop(sent);
            // (the last the server has of it: its spectrum, and the monitor if it listens here, a chain block's worth
            // at a time: the monitor's codec (Opus) takes 20 ms frames, not a datagram's 7.5 ms)
            self.spectrum.feed(&self.sent_now);
            // (demodulated always, for its audio spectrum in the status; to the as-sent monitor if it listens)
            let mut mon = self.monitor_sent.lock();
            self.mon_sent.extend_from_slice(&self.sent_now);
            while self.mon_sent.len() >= BLOCK {
                let block: Vec<Complex32> = self.mon_sent.drain(..BLOCK).collect();
                let a = self.mon_s.run(self.chain.params(), &block);
                self.aspec_sent.feed(&a, Instant::now());
                to_monitor(&mut mon, &a);
            }
            drop(mon);
            self.sent_now.clear();
            let last = o.ending && !finishing && self.iq.is_empty();
            let flags = proto::hlt1::KEY | if last { proto::hlt1::LAST } else { 0 };
            proto::hlt1::iq(&mut self.dgram, self.seq, o.index, 0, flags, self.burst, &self.pairs);
            // (tests: this thread held up between its clock reading and the burst's first datagram going)
            #[cfg(test)]
            if o.sent == 0 {
                test_stall(&STALL_SEND_US, now);
            }
            let _ = self.sender.data(&self.dgram);
            o.rec.sent(self.seq, o.index, &self.dgram);
            self.seq = self.seq.wrapping_add(1);
            o.index += self.pairs.len() as u32;
            o.sent += n as u64;
            if o.sent == 360 {
                o.t0 = Some(first_sent());
            }
            if starved > 0 {
                self.status.lock().starved += starved;
                // (the catch-up after a hold-up can run ahead of the mic audio still on its way: what was padded is
                // dropped when it comes too, so the delay doesn't grow)
                if caught_up && !data && self.spec.test.is_none() {
                    o.skip += starved;
                }
            }
            if last {
                self.phase = Phase::Idle;
                // (a data transmission stopped early says so: its own state carries the same)
                let why = match self.data.as_ref().filter(|_| self.data_keyed()).map(|d| d.cancel.as_deref()) {
                    Some(Some("cancelled")) => "data cancelled".to_string(),
                    Some(Some(by)) => format!("data stopped by {by}"),
                    Some(None) => DATA_SENT.to_string(),
                    None => "PTT released".to_string(),
                };
                self.ended(&why);
                return;
            }
        }
    }

    /// The lease and the time-out.
    fn watch(&mut self, now: Instant) {
        let (start, ending) = match &self.phase {
            Phase::Idle => {
                // A radio gone quiet mid-over (cut for it): its last word, keyed, isn't left standing once the over is
                // cut and the radio told to stop; it reports only when asked, so nothing else would clear it (an
                // amplifier's band following waits on it, for good: seen on .67 when its reference failed mid-over).
                if now.duration_since(self.last_hls_at) > HLS_SILENCE {
                    let mut s = self.status.lock();
                    if s.keyed {
                        s.keyed = false;
                        s.state = None;
                    }
                }
                // Held off for the temperature, TX not allowed: the radio reports only when asked, so an empty abort
                // once a second (it aborts nothing) keeps the temperature coming, and the hold can end.
                if self.temp_hold && self.stray_off_at.is_none_or(|t| now >= t + Duration::from_secs(1)) {
                    self.stray_off_at = Some(now);
                    proto::hlt1::iq(&mut self.dgram, self.seq, 0, 0, proto::hlt1::ABORT, self.burst, &[]);
                    let _ = self.sender.data(&self.dgram);
                    self.seq = self.seq.wrapping_add(1);
                }
                // RX AGC and receivers stay frozen briefly after RF is off.
                if self.last_end.is_some_and(|t| now >= t + Duration::from_millis(200)) {
                    self.keyed_flag.store(false, Ordering::Release);
                    self.mute_flag.store(false, Ordering::Release);
                    self.last_end = None;
                }
                return;
            }
            Phase::Over(o) => (o.start, o.ending),
            Phase::Tune(t) => (*t, false),
        };
        // HLS1 comes at least every 100 ms while TX is allowed: none for 500 ms (after the first 500 ms) is a
        // radio that stopped answering.
        if now.duration_since(start) > HLS_SILENCE && now.duration_since(self.last_hls_at) > HLS_SILENCE {
            self.cut("no status from the radio (its stream stopped?)");
        } else if !ending
            && !self.data_keyed()
            && !matches!(&self.atu, Some(AtuRun { why: AtuWhy::Before { leased: false }, .. }))
            && now.duration_since(self.last_renew) > LEASE
        {
            self.cut("connection lost (no PTT renewal)");
        } else {
            let limit = match &self.sweep {
                Some(x) => (sweep::limit_ms(x.req.freqs.len()) as u32).div_ceil(1_000),
                None if matches!(self.phase, Phase::Tune(_)) => self.cfg.tune_timeout_s,
                None => self.timeout_s(),
            };
            let left = limit as f32 - now.duration_since(start).as_secs_f32();
            if left <= 0.0 {
                self.cut(&format!("transmit time-out ({limit} s)"));
            } else {
                let mut s = self.status.lock();
                s.timeout_s = limit;
                let tot = s.warning.as_deref().is_some_and(|w| w.starts_with("time-out in"));
                if left <= 10.0 && self.sweep.is_none() {
                    s.warning = Some(format!("time-out in {:.0} s", left.ceil()));
                } else if tot {
                    s.warning = None;
                }
            }
        }
    }

    /// Stop transmitting now: abort the burst, TX not allowed.
    /// The radio dropped a datagram for want of room in its FIFO (overflow): the timeline is ahead of its reader (it
    /// keyed later than this assumed, or its reading was held up), and every later datagram would land past the
    /// FIFO's end too, until it ran dry and unkeyed. The radio keeps its next expected sample where the dropped
    /// datagram began, and drops as late any datagram before it (theirs are all 360 samples, so one is either before
    /// it or at it), so: send again from the last datagram it surely kept (those it has after all are dropped as
    /// late, and the first it lacks lands where it belongs: nothing lost, no gap), at a timeline moved to its reader
    /// (where its report puts it: what it kept less what it holds) so the FIFO comes back to `FIFO_TARGET`. A data
    /// transmission (and the test tone) drops as much of its source as the timeline moves, keeping its time; voice
    /// loses nothing (only that much more delay) and CW plays later, as for a hold-up. The radio's faults are
    /// cleared, so the next overflow is seen too.
    fn recover(&mut self, h: &Hls1, now: Instant) {
        let on = self.gate.on.load(Ordering::SeqCst);
        let keep_time = self.data_keyed() || self.spec.test.is_some();
        let Phase::Over(o) = &mut self.phase else { return };
        let Some(t0) = o.t0 else { return };
        if o.sent == 0 || o.rec.cleared.is_some() && !o.rec.clear_seen {
            return;
        }
        if o.rec.count == RECOVERIES {
            if o.rec.clear_seen {
                tracing::warn!("radio: its TX FIFO overflowed again: {RECOVERIES} recoveries this over, no more");
                o.rec.clear_seen = false;
            }
            return;
        }
        o.rec.count += 1;
        // From the newest datagram it surely kept (none reported yet: the oldest kept here, the burst's start if
        // it's all here).
        let all = o.rec.hist.front().is_some_and(|f| f.1 == 0);
        let kept_end = o
            .rec
            .acked
            .and_then(|a| o.rec.hist.iter().rev().find(|e| seq_le(e.0, a)))
            .map(|e| e.1 + u16::from_le_bytes([e.2[20], e.2[21]]) as u32);
        let from = match kept_end {
            Some(e) => e,
            None if all => 0,
            None => o.rec.hist.front().map_or(o.index, |f| f.1),
        };
        // What it kept ends where the first datagram it dropped begins: at or before the one this report is of (its
        // seq is copied as each datagram arrives, before it's judged), and almost always that one.
        let kept = o.rec.hist.iter().find(|e| e.0 == h.seq).map_or(from, |e| e.1.max(from));
        let back = o.index - from;
        o.rec.resend = o.rec.hist.iter().filter(|e| e.1 >= from).map(|e| e.2.clone()).collect();
        o.rec.hist.retain(|e| e.1 < from);
        o.index = from;
        o.sent -= back as u64;
        // The radio's reader: what it kept less what it holds. The timeline: what's due there is that and
        // `FIFO_TARGET` (due = (now − t0 − trim) × 48 kHz + 360).
        let reader = kept as f64 - h.fifo as f64;
        let ahead = (reader + FIFO_TARGET - 360.0) / 48_000.0 + o.trim;
        let t0_new =
            if ahead >= 0.0 { now - Duration::from_secs_f64(ahead) } else { now + Duration::from_secs_f64(-ahead) };
        let moved = t0_new.saturating_duration_since(t0);
        o.t0 = Some(t0_new);
        if keep_time {
            o.skip += (moved.as_secs_f64() * 48_000.0) as u64;
        }
        let _ = self.sender.command(0x34, on);
        o.rec.cleared = Some(self.seq);
        o.rec.clear_seen = false;
        tracing::warn!(
            "radio: its TX FIFO overflowed ({:?}, holding {}): sending again from sample {from} ({} datagrams), \
             {:.1} ms later (recovery {})",
            h.state,
            h.fifo,
            o.rec.resend.len(),
            moved.as_secs_f64() * 1e3,
            o.rec.count
        );
    }

    fn cut(&mut self, why: &str) {
        let flags = proto::hlt1::ABORT;
        proto::hlt1::iq(&mut self.dgram, self.seq, 0, 0, flags, self.burst, &[]);
        let _ = self.sender.data(&self.dgram);
        self.seq = self.seq.wrapping_add(1);
        let off = self.ctl(false, false, false, 0).1;
        self.stale_on(off);
        let _ = self.sender.command(0x34, off);
        self.lpbk_set = false;
        self.phase = Phase::Idle;
        self.mic.clear();
        self.iq.clear();
        self.modem.clear();
        self.rade_speech.clear();
        if let Some(r) = self.rade.as_mut() {
            r.drop_over();
        }
        tracing::warn!("TX cut: {why}");
        self.log.rec.cut = true;
        self.ended(why);
    }

    fn ended(&mut self, why: &str) {
        self.last_end = Some(Instant::now());
        self.radio_ending = self.last_end;
        // (a sweep's: how it ended; the spec back once the radio's own sequence is over, see `sweep_step`)
        let swept = self.sweep.as_mut().map(|x| {
            let how = x.how.get_or_insert_with(|| sweep::How::Stopped(why.to_string()));
            x.stage = SweepStage::After(Instant::now() + SWEEP_AFTER);
            match how {
                sweep::How::Done => SWEEP_DONE.to_string(),
                sweep::How::Band(r) | sweep::How::Stopped(r) => r.clone(),
            }
        });
        let why = swept.as_deref().unwrap_or(why);
        if self.cw_trim > 0 {
            self.cw_trim = 0;
            let _ = self.writes.send(proto::tx_drive(self.drive4(), self.pa_on()));
        }
        if let Some(t) = self.keyed_at.take() {
            let mut rec = std::mem::take(&mut self.log).finish();
            rec.duration_s = t.elapsed().as_secs_f32();
            rec.result = why.to_string();
            // (CW and tune: the gateware makes the carrier, nothing is sent as I/Q)
            if !matches!(rec.mode.as_str(), "CW" | "Tune") {
                rec.spectrum = self.spectrum.average();
            }
            if self.data_keyed() {
                let d = self.data.as_ref().unwrap();
                rec.text = match &d.req.stream {
                    Some(s) => s.0.lock().text(),
                    None => d.req.text.clone(),
                };
            }
            tracing::info!("TX off after {:.2} s ({}): {why}; {}", rec.duration_s, self.radio, rec.summary());
            let rec = Arc::new(rec);
            self.overs.lock().retain(|tx| tx.send(rec.clone()).is_ok());
        }
        let mut s = self.status.lock();
        s.ptt = false;
        s.tune = false;
        s.reason = Some(why.to_string());
        drop(s);
        if let Some(x) = self.ext.take() {
            self.status.lock().ext.clear();
            self.set_spec(x.saved);
        }
        if self.data_keyed() {
            let d = self.data.as_ref().unwrap();
            let (state, reason) = match &d.cancel {
                Some(c) => (DataState::Cancelled, c.clone()),
                None if why == DATA_SENT => (DataState::Done, String::new()),
                None => (DataState::Failed, why.to_string()),
            };
            self.data_finish(state, reason);
        }
        self.notify.notify_waiters();
    }

    /// A program's transmission keyed: at its carrier and drive (never above the session's), the session's spec kept
    /// for after. Refused (and said why) while anything else has the transmitter.
    fn ext_key(&mut self, e: ExtSpec) {
        if let Some(x) = self.ext.as_mut() {
            // (keyed already: a new carrier or drive while on the air, as a program's VFO moves; a carrier outside
            // the bands ends the over)
            x.drive4 = e.drive4;
            let drive4 = e.drive4.min(x.saved.drive4);
            if e.freq_hz != self.spec.freq_hz || drive4 != self.spec.drive4 {
                let spec = TxSpec { freq_hz: e.freq_hz, drive4, ..self.spec.clone() };
                if let Some(r) = self.ext_refusal(&spec) {
                    tracing::info!("a program's transmission stopped: {r}");
                    self.unkey();
                    self.status.lock().reason = Some(r);
                    self.notify.notify_waiters();
                    return;
                }
                self.set_spec(spec);
            }
            return;
        }
        let busy = if !matches!(self.phase, Phase::Idle) {
            Some("the transmitter is in use (PTT, tune, the key or another transmission)")
        } else if self.sweep.is_some() {
            Some("an SWR sweep has the transmitter")
        } else if self.data.is_some() {
            Some("a data transmission has the transmitter")
        } else {
            // (the session's mode is its own: the program sends its own I/Q, CW or not; the key stops it)
            None
        };
        if let Some(why) = busy {
            tracing::info!("a program's transmission refused: {why}");
            self.status.lock().reason = Some(format!("a program's transmission refused: {why}"));
            self.notify.notify_waiters();
            return;
        }
        let saved = self.spec.clone();
        let spec = TxSpec {
            freq_hz: e.freq_hz,
            drive4: e.drive4.min(saved.drive4),
            params: TxParams::data(dsp::tx::TxMode::Usb),
            test: None,
            cw: false,
            ..saved.clone()
        };
        if let Some(r) = self.ext_refusal(&spec) {
            tracing::info!("a program's transmission refused: {r}");
            self.status.lock().reason = Some(format!("a program's transmission refused: {r}"));
            self.notify.notify_waiters();
            return;
        }
        self.spec = spec;
        self.chain.configure(self.spec.chain_params());
        self.ext = Some(ExtRun { saved, drive4: e.drive4, last: [Complex32::default(); 2] });
        self.key(false);
        if matches!(self.phase, Phase::Over(_)) {
            self.status.lock().ext = e.label.clone();
            (self.log.rec.mode, self.log.rec.label) = (e.mode, e.label);
        } else if let Some(x) = self.ext.take() {
            // (the key itself refused: the session's spec back)
            self.set_spec(x.saved);
        }
    }

    /// Why a program can't transmit with this spec: the transmitter's own refusals, and the bands over its carrier ±
    /// `EXT_SPAN_HZ` (its signal is whatever it sends).
    fn ext_refusal(&mut self, spec: &TxSpec) -> Option<String> {
        let keep = std::mem::replace(&mut self.spec, spec.clone());
        let r = self.refusal().or_else(|| {
            let (lo, hi) = (spec.freq_hz - EXT_SPAN_HZ, spec.freq_hz + EXT_SPAN_HZ);
            (!self.allowed(spec, lo, hi))
                .then(|| format!("{:.4}–{:.4} MHz is outside the bands allowed here", lo / 1e6, hi / 1e6))
        });
        self.spec = keep;
        r
    }

    /// The program's I/Q, queued as the radio takes it: conjugated, as the chain's is (measured over the air on
    /// 2026-12-11: unconjugated, a program's USB went out as LSB).
    fn ext_iq(&mut self, v: Vec<Complex32>) {
        if self.ext.is_none() {
            return;
        }
        let Phase::Over(o) = &mut self.phase else { return };
        if o.ending {
            return;
        }
        if o.t0.is_none() {
            o.t0 = Some(Instant::now() + JITTER);
        }
        self.last_renew = Instant::now();
        let x = self.ext.as_mut().unwrap();
        for z in v {
            let z = if z.norm_sqr() > 1.0 { z / z.norm() } else { z }.conj();
            x.last = [x.last[1], z];
            self.iq.push_back(z);
        }
        let excess = self.iq.len().saturating_sub(EXT_MAX);
        self.iq.drain(..excess);
    }

    /// The program's transmission stopped by the transmitter's side (the operator): let go.
    fn ext_end(&mut self) {
        if matches!(self.phase, Phase::Over(_)) {
            self.unkey();
        }
    }

    /// While a sweep has the transmitter: what the operator does stops it (and is done again once it's free), what
    /// anything else asks waits or is refused. None: dealt with.
    fn sweep_command(&mut self, c: TxCmd) -> Option<TxCmd> {
        if self.sweep.is_none() {
            return Some(c);
        }
        match c {
            TxCmd::SweepStop => self.sweep_stop("stopped"),
            // (PTT let go too: whatever stops everything on the air says it)
            TxCmd::Ptt(false) | TxCmd::Tune(false) => self.sweep_stop("stopped"),
            TxCmd::Ptt(true)
            | TxCmd::Tune(true)
            | TxCmd::CwKey { down: true, .. }
            | TxCmd::CwText(..)
            | TxCmd::Atu(true)
            | TxCmd::ExtStop => self.sweep_stop("the operator (PTT, tune or the key)"),
            TxCmd::Spec(s) => self.sweep.as_mut().unwrap().saved = s,
            TxCmd::Config(c) => {
                *self.config.lock() = c.clone();
                self.sweep.as_mut().unwrap().cfg = Some(c);
                self.sweep_stop("the transmitter's settings were changed");
            }
            TxCmd::PttAuto(true) => {
                self.status.lock().reason = Some("PTT refused: an SWR sweep has the transmitter".into());
                self.notify.notify_waiters();
            }
            TxCmd::Sweep(_)
            | TxCmd::SweepListen(_)
            | TxCmd::Renew
            | TxCmd::Ppm(_)
            | TxCmd::TxLna(_)
            | TxCmd::Data(_)
            | TxCmd::DataCancel { .. }
            | TxCmd::ExtKey(Some(_)) => return Some(c),
            _ => {}
        }
        None
    }

    /// Sweep a band: checked, then the filters and the radio's limits written; keyed by `sweep_step`.
    fn sweep_start(&mut self, req: sweep::Req) {
        let busy = if self.sweep.is_some() {
            Some("a sweep is running already")
        } else if !matches!(self.phase, Phase::Idle) || self.ext.is_some() || self.atu.is_some() {
            Some("the transmitter is in use")
        } else if self.data.is_some() {
            Some("a data transmission is due")
        } else if self.spec.xvtr.is_some() {
            Some("a transverter is chosen: pick an HF band first")
        } else if self.rehearse {
            Some("the transmit audio is being rehearsed")
        } else if self.temp_s.is_some_and(|t| t >= self.cfg.temp_warn_c) {
            Some("the PA is too warm")
        } else if req.freqs.is_empty() || req.freqs.len() > 4 * sweep::MAX_POINTS {
            Some("nothing to measure")
        } else {
            None
        };
        let id = req.id;
        let refuse = |s: &State, how: sweep::How| {
            tracing::info!("SWR sweep refused: {how:?}");
            s.sweep_emit(sweep::Event::Ended { id, how, level_db: 0.0 });
        };
        if let Some(why) = busy {
            return refuse(self, sweep::How::Stopped(why.into()));
        }
        let saved = self.spec.clone();
        // (the PA on, as for any over: off, the RF leaves by another port. The amplifier's key held off. The radio's
        // drive at its lowest, so its power has a ceiling whatever the level.)
        self.spec = TxSpec {
            freq_hz: req.freqs[0],
            params: TxParams::data(TxMode::Usb),
            drive4: sweep::DRIVE4,
            drive_db: 0.0,
            pa: true,
            loopback: false,
            ptt_out: false,
            cw: false,
            test: None,
            ..saved.clone()
        };
        let freqs = req.freqs.clone();
        self.sweep = Some(SweepRun {
            req,
            saved,
            cfg: None,
            stage: SweepStage::Prep(Instant::now() + SWEEP_PREP),
            level_db: sweep::START_DB,
            reads: Vec::new(),
            zero: 0.0,
            made: 0,
            levels: 0,
            over: 0,
            how: None,
        });
        // (every frequency of it, before any: inside the bands, and by one filter)
        let code = tx_oc(&self.cfg, &self.spec);
        let bad = self.refusal().or_else(|| {
            freqs.iter().find_map(|&f| {
                let s = TxSpec { freq_hz: f, ..self.spec.clone() };
                if !self.allowed(&s, f - SWEEP_SPAN_HZ, f + SWEEP_SPAN_HZ) {
                    Some(format!("{:.4} MHz is outside the bands allowed here", f / 1e6))
                } else if tx_oc(&self.cfg, &s) != code || oc::band_name(f) != oc::band_name(freqs[0]) {
                    Some("more than one band or filter in one sweep".into())
                } else {
                    None
                }
            })
        });
        if let Some(r) = bad {
            let x = self.sweep.take().unwrap();
            self.spec = x.saved;
            return refuse(self, sweep::How::Stopped(r));
        }
        self.status.lock().sweep = true;
        self.written_spec = None;
        self.write_spec();
        self.write_io();
        self.write_rx_oc();
        self.notify.notify_waiters();
    }

    /// The sweep stopped: faded out if it's on the air.
    fn sweep_stop(&mut self, why: &str) {
        let Some(x) = &mut self.sweep else { return };
        if x.how.is_some() {
            return;
        }
        x.how = Some(sweep::How::Stopped(why.into()));
        if matches!(self.phase, Phase::Idle) {
            x.stage = SweepStage::After(Instant::now());
        } else {
            self.unkey();
        }
    }

    /// Keyed when its filters are set, its carrier kept ahead, and the transmitter's own spec back at its end.
    fn sweep_step(&mut self, now: Instant) {
        let Some(x) = &mut self.sweep else { return };
        match x.stage {
            SweepStage::Prep(at) if now >= at => {
                x.stage = SweepStage::Zero(None);
                let band = x.req.band.clone();
                self.key(false);
                if matches!(self.phase, Phase::Over(_)) {
                    (self.log.rec.mode, self.log.rec.label) = ("VSWR sweep".into(), band);
                } else {
                    let why = self.status.lock().reason.clone().unwrap_or_else(|| "refused".into());
                    self.sweep_stop(&why);
                }
            }
            SweepStage::After(at) if now >= at => {
                let x = self.sweep.take().unwrap();
                if let Some(c) = x.cfg {
                    self.cfg = c;
                }
                self.written_spec = None;
                self.set_spec(x.saved);
                self.write_rx_oc();
                self.write_io();
                self.status.lock().sweep = false;
                let how = x.how.unwrap_or_else(|| sweep::How::Stopped("stopped".into()));
                self.sweep_emit(sweep::Event::Ended { id: x.req.id, how, level_db: x.level_db });
                self.notify.notify_waiters();
                return;
            }
            _ => {}
        }
        let (Phase::Over(o), Some(x)) = (&mut self.phase, &mut self.sweep) else { return };
        if o.ending {
            return;
        }
        if o.t0.is_none() {
            o.t0 = Some(now + JITTER);
        }
        while self.iq.len() < 4_800 {
            let a = match x.made.checked_sub(SWEEP_SILENCE) {
                None => 0.0,
                Some(i) if i < dsp::tx::RAMP => fade(dsp::tx::RAMP - 1 - i, dsp::tx::RAMP),
                Some(_) => 1.0,
            };
            self.iq.push_back(Complex32::new(a, 0.0));
            x.made += 1;
        }
    }

    /// A power reading while the sweep is keyed.
    fn sweep_read(&mut self, now: Instant, fwd: u16, rev: u16) {
        let k = 10f32.powf(self.cal().meter_db / 10.0);
        let Some(x) = &mut self.sweep else { return };
        match x.stage {
            SweepStage::Zero(None) => {
                x.reads = vec![(fwd, rev)];
                x.stage = SweepStage::Zero(Some(now));
            }
            SweepStage::Zero(Some(t)) if now < t + SWEEP_ZERO => x.reads.push((fwd, rev)),
            SweepStage::Zero(Some(t)) => {
                x.zero = x.reads.iter().map(|r| r.1 as f32).sum::<f32>() / x.reads.len() as f32;
                x.reads.clear();
                // (the carrier is all the way up 75 ms in)
                x.stage = SweepStage::Level(t + Duration::from_millis(100));
            }
            SweepStage::Level(from) if now >= from => {
                x.reads.push((fwd, rev));
                if x.reads.len() < 4 {
                    return;
                }
                let m = sweep::measure(0.0, &x.reads, x.zero, 1.0);
                x.reads.clear();
                if let Some(l) = sweep::next_level(x.level_db, m.fwd_raw).filter(|_| x.levels < sweep::LEVELS) {
                    x.levels += 1;
                    x.level_db = l;
                    x.stage = SweepStage::Level(now + Duration::from_millis(sweep::LEVEL_SETTLE_MS));
                } else if m.fwd_raw < sweep::MIN_FWD {
                    x.how = Some(sweep::How::Band(format!(
                        "almost no forward power ({:.0} mW): the filter board or the PA?",
                        m.fwd_w * k * 1e3
                    )));
                    self.unkey();
                } else {
                    x.stage = SweepStage::Point(0, now);
                }
            }
            SweepStage::Point(i, from) if now >= from => {
                x.reads.push((fwd, rev));
                if x.reads.len() < sweep::READS {
                    return;
                }
                let point = sweep::measure(x.req.freqs[i], &x.reads, x.zero, k);
                x.reads.clear();
                let id = x.req.id;
                let next = x.req.freqs.get(i + 1).copied();
                match next {
                    Some(f) => {
                        x.stage = SweepStage::Point(i + 1, now + Duration::from_millis(sweep::SETTLE_MS));
                        self.spec.freq_hz = f;
                        // (at once, and again by the way that's acknowledged and repeated if it's lost)
                        let w = (0x33, proto::phase_inc(f, self.ppm));
                        let _ = self.sender.command(w.0, w.1);
                        let _ = self.writes.send(w);
                    }
                    None => {
                        x.how = Some(sweep::How::Done);
                        self.unkey();
                    }
                }
                self.sweep_emit(sweep::Event::Point { id, point });
            }
            _ => {}
        }
    }

    fn sweep_emit(&self, e: sweep::Event) {
        self.sweeps.lock().retain(|tx| tx.send(e.clone()).is_ok());
    }

    /// A data transmission has the transmitter (keyed for it).
    /// The transmit time-out in force: the config's, kept inside the gateware's own key-down limit (with its margin)
    /// where that's only 8 bits (an older gateware: 245 s).
    fn timeout_s(&self) -> u32 {
        effective_timeout_s(self.cfg.timeout_s, self.long_key)
    }

    fn data_keyed(&self) -> bool {
        self.data.as_ref().is_some_and(|d| matches!(d.state, DataState::Armed | DataState::OnAir))
    }

    /// The data transmission's state to whoever listens, and into the status.
    fn data_emit(&self, st: DataStatus) {
        self.status.lock().data = Some(st.clone());
        self.data_events.lock().retain(|tx| tx.send(st.clone()).is_ok());
        self.notify.notify_waiters();
    }

    fn data_status(&self, reason: &str) -> Option<DataStatus> {
        let d = self.data.as_ref()?;
        let len = d.req.audio.len() as f64 / 48_000.0;
        Some(DataStatus {
            id: d.req.id,
            state: d.state,
            reason: reason.into(),
            start: d.start,
            // (streamed: open-ended)
            end: if d.req.stream.is_some() { None } else { Some(d.req.at + Duration::from_secs_f64(len)) },
            label: d.req.label.clone(),
        })
    }

    /// The data transmission is over (or never started): said so, and the transmitter's own spec back.
    fn data_finish(&mut self, state: DataState, reason: String) {
        let Some(d) = &mut self.data else { return };
        d.state = state;
        let st = self.data_status(&reason).unwrap();
        let d = self.data.take().unwrap();
        if state == DataState::Refused || state == DataState::Failed {
            tracing::info!("data transmission {}: {:?}: {reason}", d.req.id, state);
        }
        if let Some(saved) = d.saved {
            self.set_spec(saved);
        }
        self.data_emit(st);
    }

    /// A data transmission asked for: queued, or a new waveform for the one in hand.
    fn data_req(&mut self, r: DataReq) {
        let refuse = |s: &Self, r: &DataReq, why: &str| {
            s.data_emit(DataStatus {
                id: r.id,
                state: DataState::Refused,
                reason: why.into(),
                start: None,
                end: None,
                label: r.label.clone(),
            });
        };
        let end = r.at + Duration::from_secs_f64(r.audio.len() as f64 / 48_000.0);
        if r.stream.is_none() && Instant::now() + Duration::from_millis(100) >= end {
            return refuse(self, &r, "too late: its time has passed");
        }
        match &mut self.data {
            Some(d) if d.req.id == r.id => {
                let mut wider = None;
                if d.req.stream.is_some() || r.stream.is_some() {
                    // (a streamed one changes through its stream)
                } else if d.state == DataState::Queued {
                    d.req = r;
                } else {
                    // (on the air: the new waveform from where the old one had got to; its time never moves. A
                    // short crossfade into it: cut over mid-cycle, the step would ring in the filter, over full scale.)
                    let old = std::mem::replace(&mut d.req.audio, r.audio);
                    d.fade = Some((old, d.pos));
                    d.req.text = r.text;
                    // (at another frequency: the passband moved with it, wide enough for both while the old fades out;
                    // kept, the new tones would fall outside it and hardly go out)
                    if (r.low_hz, r.high_hz) != (d.req.low_hz, d.req.high_hz) {
                        (d.req.low_hz, d.req.high_hz) = (d.req.low_hz.min(r.low_hz), d.req.high_hz.max(r.high_hz));
                        wider = Some((d.req.low_hz, d.req.high_hz));
                    }
                }
                if let Some((lo, hi)) = wider {
                    (self.spec.params.low_hz, self.spec.params.high_hz) = (lo, hi);
                    self.chain.configure(self.spec.chain_params());
                }
                let st = self.data_status("").unwrap();
                self.data_emit(st);
            }
            Some(d) if d.state != DataState::Queued => refuse(self, &r, DATA_OTHER),
            _ => {
                if self.data.is_some() {
                    self.data_finish(DataState::Cancelled, DATA_REPLACED.into());
                }
                self.data = Some(DataRun {
                    req: r,
                    state: DataState::Queued,
                    pos: 0,
                    cancel: None,
                    saved: None,
                    start: None,
                    fade: None,
                    ended: false,
                });
                let st = self.data_status("").unwrap();
                self.data_emit(st);
            }
        }
    }

    /// Stop the data transmission (`id` 0: whichever): dropped if queued; on the air, faded out if `now`.
    fn data_cancel(&mut self, id: u32, now: bool, why: &str) {
        let Some(d) = &mut self.data else { return };
        if id != 0 && d.req.id != id {
            return;
        }
        match d.state {
            DataState::Queued => self.data_finish(DataState::Cancelled, why.into()),
            DataState::Armed | DataState::OnAir if now => {
                d.cancel = Some(why.into());
                d.pos = d.req.audio.len() as i64;
                d.ended = true;
                // (what's in the chain goes out, then its tail and the fade: no click)
                self.unkey();
            }
            _ => {}
        }
    }

    /// Key for the data transmission when it's due; on the air when its first sample is.
    fn data_step(&mut self, now: Instant) {
        let Some(d) = &mut self.data else { return };
        match d.state {
            DataState::Queued if now + DATA_LEAD >= d.req.at => {}
            DataState::Armed => {
                if d.start.is_some_and(|t| now >= t) {
                    d.state = DataState::OnAir;
                    let st = self.data_status("").unwrap();
                    self.data_emit(st);
                }
                return;
            }
            _ => return,
        }
        // Pre-PTT: its tune first, at its frequency; it waits, and goes out late if it must (part of a timed slot lost).
        if matches!(&self.atu, Some(AtuRun { why: AtuWhy::Before { leased: false }, .. })) {
            return;
        }
        let hz = d.req.freq_hz;
        if self.atu_tune_at(hz, false) {
            return;
        }
        if !matches!(self.phase, Phase::Idle) || self.atu.is_some() || self.sweep.is_some() {
            return self.data_finish(DataState::Refused, DATA_BUSY.into());
        }
        let Some(d) = &mut self.data else { return };
        // The transmission's own spec: its carrier and emission, the data chain with its passband; the transmitter's back
        // after it.
        let at = d.req.at;
        let saved = self.spec.clone();
        let params = data_params(&d.req);
        let (drive4, drive_db) = d.req.drive.unwrap_or((saved.drive4, saved.drive_db));
        let spec = TxSpec {
            freq_hz: d.req.freq_hz,
            params,
            drive4,
            drive_db,
            cw: false,
            test: None,
            rade: false,
            ..saved.clone()
        };
        d.saved = Some(saved);
        self.spec = spec;
        self.chain.configure(self.spec.chain_params());
        if let Some(r) = self.refusal() {
            return self.data_finish(DataState::Refused, r);
        }
        self.key(false);
        if matches!(self.phase, Phase::Over(_)) {
            let d = self.data.as_ref().unwrap();
            (self.log.rec.mode, self.log.rec.label, self.log.rec.level_db) =
                (d.req.mode.clone(), d.req.label.clone(), d.req.level_db.min(0.0));
        }
        let Phase::Over(o) = &mut self.phase else {
            let r = self.status.lock().reason.clone().unwrap_or_else(|| "refused".into());
            return self.data_finish(DataState::Refused, r);
        };
        // Sample j into the chain is on the air (j + the chain's delay + the radio's FIFO) / 48 kHz after t0: the
        // waveform's sample 0 then belongs at j = (at − t0) × 48 kHz − those; late, j is negative: start part way in.
        // (t0 a little after now, as a voice over's: the radio must have TX allowed before the burst's first datagram,
        // or it ignores the burst)
        let t0 = now + JITTER;
        o.t0 = Some(t0);
        let ahead = if at >= t0 { (at - t0).as_secs_f64() } else { -(t0 - at).as_secs_f64() };
        let lag = self.chain.delay() as f64 + FIFO_TARGET;
        let d = self.data.as_mut().unwrap();
        d.pos = -((ahead * 48_000.0 - lag).round() as i64);
        if let Some(s) = &d.req.stream {
            // (streamed: from its first sample, however late; it's told how far ahead of the air it's read)
            d.pos = d.pos.min(0);
            s.0.lock().set_lag((lag + 4_800.0) as u64);
        }
        let first = d.pos.max(0) as f64 / 48_000.0;
        d.start = Some(d.req.at + Duration::from_secs_f64(first));
        d.state = DataState::Armed;
        tracing::info!(
            "data transmission {} keyed at {:.6} MHz, its start {:+.3} s from now",
            d.req.id,
            d.req.freq_hz / 1e6,
            ahead
        );
        let st = self.data_status("").unwrap();
        self.data_emit(st);
    }

    /// The waveform into the chain, kept 100 ms ahead of what's sent; at its end, unkeyed (the tail and the fade).
    fn data_feed(&mut self) {
        if !self.data_keyed() {
            return;
        }
        let Phase::Over(o) = &self.phase else { return };
        if o.ending {
            return;
        }
        let d = self.data.as_ref().unwrap();
        let (amp, _) = data_gains(&d.req);
        if let Some(s) = d.req.stream.clone() {
            return self.stream_feed(&s, amp);
        }
        let (audio, mut pos, fade) = (d.req.audio.clone(), d.pos, d.fade.clone());
        let len = audio.len() as i64;
        let at = |a: &[f32], i: i64| if (0..a.len() as i64).contains(&i) { a[i as usize] } else { 0.0 };
        while self.iq.len() + self.mic.len() < 4_800 && pos < len {
            for _ in 0..BLOCK {
                let mut v = at(&audio, pos);
                if let Some((old, from)) = &fade {
                    let k = pos - from;
                    if (0..DATA_FADE).contains(&k) {
                        let w = 0.5 - 0.5 * (std::f32::consts::PI * k as f32 / DATA_FADE as f32).cos();
                        v = w * v + (1.0 - w) * at(old, pos);
                    }
                }
                let v = v * amp;
                self.mic.push_back(v);
                pos += 1;
            }
            self.run_chain();
        }
        let d = self.data.as_mut().unwrap();
        d.pos = pos;
        if d.fade.as_ref().is_some_and(|(_, from)| pos >= from + DATA_FADE) {
            d.fade = None;
        }
        if pos >= len {
            self.unkey();
        }
    }

    /// A streamed transmission's waveform into the chain, kept 100 ms ahead (silence first, while `pos` < 0); when its
    /// stream ends, unkeyed.
    fn stream_feed(&mut self, s: &Stream, amp: f32) {
        let mut buf = [0f32; BLOCK];
        let (mut pos, mut ended) = {
            let d = self.data.as_ref().unwrap();
            (d.pos, d.ended)
        };
        while !ended && self.iq.len() + self.mic.len() < 4_800 {
            let n = if pos < 0 {
                buf.fill(0.0);
                BLOCK
            } else {
                s.0.lock().fill(&mut buf)
            };
            if n < BLOCK {
                buf[n..].fill(0.0);
                ended = true;
            }
            self.mic.extend(buf.iter().map(|v| v * amp));
            pos += BLOCK as i64;
            self.run_chain();
        }
        let d = self.data.as_mut().unwrap();
        d.pos = pos;
        d.ended = ended;
        if ended {
            self.unkey();
        }
    }

    /// The key jack (the last `HLS1`'s inputs) and the mode, sent on a change.
    fn jack_step(&mut self) {
        let Some(h) = &self.last_hls else { return };
        let j = Jack { tip: h.inputs & 1 != 0, ring: h.inputs & 2 != 0, cw: self.spec.cw };
        if self.jack_sent != Some(j) {
            self.jack_sent = Some(j);
            let _ = self.jack_tx.send(j);
        }
    }

    /// Status from the radio: pacing trim, power, SWR, temperature, faults.
    fn hls1(&mut self, mut h: Hls1) {
        // A frame whose slow-ADC readings are corrupt (seen at a key-down: forward, reverse and current all at the top
        // of their range, the temperature impossible, the rest of the frame fine): the last good readings stand in, so
        // the meters and the protection don't act on it; for at most CORRUPT_MAX frames in a row (a real fault, read
        // the same again and again, counts).
        if corrupt_adc(&h) && self.corrupt_run < CORRUPT_MAX {
            self.corrupt_run += 1;
            let (f, r, t, c) = self.last_hls.as_ref().map_or((0, 0, 0, 0), |l| (l.fwd, l.rev, l.temp, l.current));
            if self.bad_logged < 5 {
                self.bad_logged += 1;
                tracing::warn!(
                    "HLS1 slow-ADC readings corrupt (fwd {}, rev {}, current {}, temp raw {}; state {:?}, seq {}): the last good ones used",
                    h.fwd,
                    h.rev,
                    h.current,
                    h.temp,
                    h.state,
                    h.seq
                );
            }
            (h.fwd, h.rev, h.temp, h.current) = (f, r, t, c);
        } else if !corrupt_adc(&h) {
            self.corrupt_run = 0;
        }
        if self.last_hls.as_ref().is_none_or(|l| l.state != h.state || l.faults != h.faults || l.burst != h.burst) {
            tracing::debug!(
                "HLS1: {:?} burst {} (ours {}) fifo {} faults {:#x} late {} zero-filled {}",
                h.state,
                h.burst,
                self.burst,
                h.fifo,
                h.faults,
                h.late,
                h.zero_filled
            );
        }
        // A loopback over (or tune) has played out: the receivers back on the ADC. Only once the radio says it's
        // idle: cleared while it still plays its FIFO out, the rest of the burst would go to the PA. (TX stays
        // allowed, as after any over.)
        if self.lpbk_set && matches!(self.phase, Phase::Idle) && h.state == TxState::Idle {
            let (a, v) = proto::tx_control(true, false, false, false, 0);
            let _ = self.writes.send((a, v | (!self.ptt_out_on() as u32) << 6));
            self.lpbk_set = false;
        }
        let cfg = self.cfg.clone();
        let k = 10f32.powf(self.cal().meter_db / 10.0);
        // (the protection acts on every reading; what's shown is the peak of the last moment)
        let fwd = power::watts(h.fwd) * k;
        let swr = power::swr(h.fwd, h.rev);
        let now = Instant::now();
        let (pf, pr) = self.pep.push(now, h.fwd, h.rev);
        // The protection's SWR: only from readings at the over's level (`SwrGate`); others say nothing either way.
        let held_swr = self.swr_gate.judge(now, h.fwd, h.rev);
        // An amplifier transmitting, reporting: its readings are the antenna's (the radio's bridge sees its input). The
        // tuner and the log go by the antenna's; the SWR protection by the worse of the two, so a mismatch past the
        // amplifier backs off and trips as one at the radio does (the radio's power limit stays on its own bridge).
        let amp_now = self.amp.lock().clone().filter(|a| a.fresh(now));
        let amp = amp_now.as_ref().and_then(|a| a.reading(now)).cloned();
        let amp_swr = amp.as_ref().and_then(|a| a.swr).filter(|s| s.is_finite() && *s >= 1.0);
        let guard_swr = match (held_swr, amp_swr) {
            (Some(r), Some(a)) => Some(r.max(a)),
            (r, a) => r.or(a),
        };
        let at_amp = amp_swr.is_some_and(|a| held_swr.is_none_or(|r| a > r));
        // Temperature: implausible readings dropped (a raw value over 12 bits, or outside −20..150 °C); a jump of
        // over 15 °C only counts once it persists (~10 readings); then smoothed over about a second.
        let raw_t = h.temperature_c();
        if !(h.temp <= 4095 && (-20.0..150.0).contains(&raw_t)) && self.bad_logged < 5 {
            self.bad_logged += 1;
            tracing::warn!(
                "HLS1 temperature implausible: raw {} ({raw_t:.0} °C); state {:?}, fwd {}, rev {}, current {}, fifo {}, seq {}, faults {:#x}",
                h.temp,
                h.state,
                h.fwd,
                h.rev,
                h.current,
                h.fifo,
                h.seq,
                h.faults
            );
        }
        if h.temp <= 4095 && (-20.0..150.0).contains(&raw_t) {
            match self.temp_s {
                None => self.temp_s = Some(raw_t),
                Some(t) if (raw_t - t).abs() > 15.0 && self.temp_jump < 10 => self.temp_jump += 1,
                Some(t) => {
                    self.temp_jump = 0;
                    let a = if (raw_t - t).abs() > 15.0 { 1.0 } else { 0.05 };
                    self.temp_s = Some(t + a * (raw_t - t));
                }
            }
            self.temp_bad_since = None;
        } else {
            self.temp_bad_since.get_or_insert(now);
        }
        self.radio_burst = Some(h.burst);
        self.last_hls_at = now;
        let temp = self.temp_s.unwrap_or(25.0);
        // Only readings that stay bad for a second count (HLS1 comes only while TX is allowed: no stale times).
        let sensor_fault = self.temp_bad_since.is_some_and(|t| now.duration_since(t) > Duration::from_secs(1));
        let active = !matches!(self.phase, Phase::Idle);
        if !active {
            self.radio_seen = None;
            self.radio_recent.clear();
        } else {
            self.radio_recent.push_back((now, h));
            if self.radio_recent.len() > 12 {
                self.radio_recent.pop_front();
            }
        }
        // The radio left the carrier with nothing here asking (a tune still on, or an over still sending its burst) and
        // no fault to say why: it stopped on its own. The gateware latches a stop's reason only if it still holds at
        // its ramp's end, and a reflected-power trip doesn't (the power is gone by then): ended here at once, with the
        // reason its readings give, not left to run on without RF.
        let seen = self.radio_seen.map(|r| r.0);
        let unasked = match &self.phase {
            Phase::Tune(_) => seen == Some(TxState::Tune),
            Phase::Over(o) => !o.ending && seen == Some(TxState::Keyed) && h.burst == self.burst,
            Phase::Idle => false,
        };
        if unasked && matches!(h.state, TxState::Ending | TxState::Idle) && h.faults & (STOP_FAULTS | UNDERRUN) == 0 {
            let start = match &self.phase {
                Phase::Tune(t) => *t,
                Phase::Over(o) => o.start,
                Phase::Idle => now,
            };
            let recent: Vec<String> = self
                .radio_recent
                .iter()
                .map(|(t, r)| {
                    format!(
                        "{} ms {:?} fwd {} rev {} temp {} I {} in {:03b}",
                        t.saturating_duration_since(start).as_millis(),
                        r.state,
                        r.fwd,
                        r.rev,
                        r.temp,
                        r.current,
                        r.inputs
                    )
                })
                .collect();
            tracing::warn!(
                "radio: stopped transmitting on its own, no fault given; its last reports: {}",
                recent.join(" | ")
            );
            let k = 10f32.powf(self.cal().meter_db / 10.0);
            let (fw, rw) = (power::watts(h.fwd) * k, power::watts(h.rev) * k);
            // (read on its ramp down: a reflected reading over the trip, or near the forward's, is the trip)
            let why = if h.rev >= self.trip_raw || (h.rev > 0 && h.rev as f32 >= 0.7 * h.fwd as f32) {
                format!(
                    "radio: stopped on reflected power over its trip ({rw:.2} W reflected of {fw:.2} W; the trip {:.2} W)",
                    self.trip_w()
                )
            } else {
                "radio: stopped transmitting without a fault".to_string()
            };
            if self.atu.is_some() && matches!(self.phase, Phase::Tune(_)) {
                self.atu_end(&why);
            } else {
                self.cut(&why);
            }
        }
        // (the trip a tune raised back once nothing is keyed: before the key jack can key, which the radio does alone)
        if matches!(self.phase, Phase::Idle) {
            self.restore_trip();
        }
        // (the tune carrier's power, for the next tune's trip)
        if matches!(self.phase, Phase::Tune(_)) && h.state == TxState::Tune {
            let w = power::watts(h.fwd) * 10f32.powf(self.cal().meter_db / 10.0);
            if w > 0.05 {
                let first = self.radio_seen.is_some_and(|r| r.0 != TxState::Tune);
                self.tune_fwd_w = Some(if first { w } else { self.tune_fwd_w.map_or(w, |p| p.max(w)) });
            }
        }
        let active = !matches!(self.phase, Phase::Idle);
        if active && self.radio_seen != Some((h.state, h.faults, h.atu)) {
            let into = match &self.phase {
                Phase::Over(o) => format!("{} ms into the over", now.duration_since(o.start).as_millis()),
                Phase::Tune(t) => format!("{} ms into the tune", now.duration_since(*t).as_millis()),
                Phase::Idle => String::new(),
            };
            let faults: Vec<&str> = h.fault_names().collect();
            tracing::info!(
                "radio: {:?}, faults [{}], ATU {}, burst {} (ours {}), FIFO {}; {into}",
                h.state,
                faults.join(", "),
                h.atu,
                h.burst,
                self.burst,
                h.fifo
            );
            self.radio_seen = Some((h.state, h.faults, h.atu));
        }
        // The radio tuning while nothing here is (an "on" that overtook an "off"): off again, at most every 300 ms.
        if !active
            && h.state == TxState::Tune
            && self.atu.is_none()
            && self.stray_off_at.is_none_or(|t| now >= t + Duration::from_millis(300))
        {
            tracing::warn!("the radio was tuning with nothing keyed here: off");
            self.stray_off_at = Some(now);
            let _ = self.sender.command(0x34, self.ctl(true, false, false, 0).1);
        }
        if let Phase::Over(o) = &mut self.phase {
            if h.state == TxState::Keyed && h.burst == self.burst {
                // Ahead of the target: send slower (and the reverse), gently.
                o.trim += (h.fifo as f64 - FIFO_TARGET) / 48_000.0 * 0.02;
                o.trim = o.trim.clamp(-0.05, 0.05);
            }
            // What the radio has kept: every datagram up to one before the one it reports, if no overflow since its
            // faults were cleared (and that report is of a datagram sent after the clear).
            let r = &mut o.rec;
            if h.burst == self.burst && h.faults & OVERFLOW == 0 && o.sent > 0 {
                r.clear_seen = true;
                let kept = h.seq.wrapping_sub(1);
                if r.cleared.is_none_or(|c| seq_le(c, kept)) && r.acked.is_none_or(|a| seq_le(a, kept)) {
                    r.acked = Some(kept);
                }
            }
        }
        // Temperature: trip, hold until cool; back-off in proportion above its point.
        if sensor_fault && active {
            self.cut("PA temperature sensor reads nonsense");
        } else if temp >= cfg.temp_trip_c {
            self.temp_hold = true;
            if active {
                self.cut(&format!("temperature {temp:.0} °C"));
            }
        } else if self.temp_hold && temp < cfg.temp_resume_c {
            self.temp_hold = false;
        }
        let temp_bo = if temp > cfg.temp_backoff_c {
            -6.0 * ((temp - cfg.temp_backoff_c) / (cfg.temp_trip_c - cfg.temp_backoff_c).max(0.1)).min(1.0)
        } else {
            0.0
        };
        // A sweep: its power is what keeps it safe, not its SWR (`sweep.rs`): cut if there's more than it ever asks for.
        if active && let Some(x) = &mut self.sweep {
            self.backoff_db = 0.0;
            x.over = if fwd > sweep::MAX_FWD_W { x.over + 1 } else { 0 };
            if x.over >= 2 {
                self.latched = Some(format!("SWR sweep: {fwd:.2} W, far more than it asked for"));
                self.latched_swr = false;
                self.cut(&format!("{fwd:.2} W, far more than a sweep asks for"));
            } else if h.state == TxState::Keyed && h.burst == self.burst {
                self.sweep_read(now, h.fwd, h.rev);
            }
        }
        // SWR: trip after 50 ms over the limit; back-off between the two limits. Forward power over the limit too.
        else if active {
            // A generic tuner's tune: every reading while the carrier is out (`atu.rs`).
            let generic = matches!(&self.atu, Some(AtuRun { how: AtuHow::Generic(_), .. }));
            if let (Some(AtuRun { how: AtuHow::Generic(g), .. }), Phase::Tune(_), TxState::Tune) =
                (&mut self.atu, &self.phase, h.state)
            {
                // (the amplifier's when it reads one: in line and putting out power; the radio's otherwise, through its
                // bypass, not "none" between its reports: that broke every steady run, a match never seen)
                g.push(now, amp_swr.or(swr));
            }
            match guard_swr {
                // (not while a tuner is searching: it passes through high SWR on the way, at the tune level; the back-off
                // and the gateware's reflected-power trip still act)
                // (nor in the over's first seconds, its grace: a tuner recalling a saved setting)
                Some(s)
                    if s >= cfg.swr_trip
                        && self.atu.is_none()
                        && !in_swr_grace(self.keyed_at, now, cfg.swr_grace_s) =>
                {
                    let since = *self.swr_over_since.get_or_insert(now);
                    if now.duration_since(since) > Duration::from_millis(50) {
                        let why = if at_amp {
                            format!("SWR {s:.1}:1 at the amplifier's output")
                        } else {
                            format!("SWR {s:.1}:1")
                        };
                        self.latched = Some(why.clone());
                        self.latched_swr = true;
                        self.cut(&why);
                    }
                }
                // (a reading off the over's level, an edge: neither over nor under; nothing going out: under)
                None if amp_swr.is_none() && swr.is_some() => {}
                _ => self.swr_over_since = None,
            }
            // (nor the back-off for a generic tuner: it passes through high SWR as it searches, and needs its power to find
            // a match; the tune level keeps it low, and the power limit and the gateware's reflected-power trip still act)
            let over_swr = guard_swr.is_some_and(|s| s > cfg.swr_backoff) && !generic;
            let over_power = fwd > cfg.max_power_w * 1.05;
            if over_swr || over_power {
                self.backoff_db = (self.backoff_db - 0.5).max(-20.0);
            } else {
                self.backoff_db = (self.backoff_db + 1.0 / 133.0).min(temp_bo);
            }
            self.backoff_db = self.backoff_db.min(temp_bo);
            // CW's envelope is the gateware's, at full scale: the back-off acts on the drive register, a step at a
            // time while still over (measured, so no step size is assumed); over at the lowest drive: cut.
            let cw_over = matches!(&self.phase, Phase::Over(o) if o.cw.is_some());
            if cw_over && (over_power || over_swr) && self.trim_at.is_none_or(|t| now >= t + Duration::from_millis(200))
            {
                self.trim_at = Some(now);
                if self.drive4().saturating_sub(self.cw_trim) == 0 {
                    self.cut(if over_power {
                        "over power at the lowest drive"
                    } else {
                        "SWR too high at the lowest drive"
                    });
                } else {
                    self.cw_trim += 1;
                    let _ = self.sender.command(0x09, proto::tx_drive(self.drive4() - self.cw_trim, self.pa_on()).1);
                }
            }
            // The tune carrier's level follows the back-off.
            if let Phase::Tune(_) = self.phase {
                let amp = self.tune_amp();
                if amp != self.tune_amp_sent {
                    self.tune_amp_sent = amp;
                    let _ = self.sender.command(0x34, self.ctl(true, false, true, amp).1);
                }
            }
        }
        // The gateware stopped us (watchdog, inhibit, its own trips).
        if active && h.state == TxState::NotAllowed {
            let names: Vec<&str> = h.fault_names().collect();
            if !names.is_empty() {
                self.phase = Phase::Idle;
                self.ended(&format!("radio: {}", names.join(", ")));
            }
        } else if active {
            // The gateware dropped the transmission itself, TX still allowed: a trip of its own (reflected power,
            // temperature, key-down limit), the inhibit input, or a burst it couldn't sequence in time. A stop fault
            // new since the last frame (they're cleared at each key-on) ends the over here too, with its reason, so
            // nothing goes on being sent into a radio that has unkeyed.
            let new = h.faults & STOP_FAULTS & !self.last_hls.as_ref().map_or(0, |l| l.faults);
            // An underrun the radio didn't ride through: it unkeyed our burst while we were still sending (gateware
            // before v0.4.1 ends the burst at any underrun; later, one that lasts 200 ms).
            let dropped = h.faults & UNDERRUN != 0
                && h.burst == self.burst
                && matches!(self.phase, Phase::Over(_))
                && matches!(h.state, TxState::Ending | TxState::Idle);
            // An overflow: a datagram didn't fit in the radio's FIFO and was dropped; sent again (`recover`).
            if h.faults & OVERFLOW != 0 && h.burst == self.burst {
                self.recover(&h, now);
            }
            if new != 0 {
                let names: Vec<&str> = Hls1 { faults: new, ..h }.fault_names().collect();
                self.cut(&format!("radio: {}", names.join(", ")));
            } else if dropped && h.faults & OVERFLOW != 0 {
                self.cut("radio: overflow, then underrun (its buffer overfilled: the samples came too early)");
            } else if dropped {
                self.cut("radio: underrun (the samples came too late)");
            } else if h.faults & UNDERRUN != 0 && self.last_hls.as_ref().is_none_or(|l| l.faults & UNDERRUN == 0) {
                tracing::debug!("HLS1: underrun, still keyed");
            }
        }
        if active
            && matches!(h.state, TxState::Keyed | TxState::Tune)
            && let Some(t) = self.keyed_at
        {
            let (lf, lr, ls) = amp
                .as_ref()
                .map_or((power::watts(h.fwd) * k, power::watts(h.rev) * k, held_swr), |a| (a.fwd_w, a.rev_w, a.swr));
            let t_ms = t.elapsed().as_millis() as u64;
            self.log.add(t_ms, &h, lf, lr, ls, self.backoff_db, temp);
            self.log.amp(t_ms, fwd, amp_now.as_ref(), amp.is_some());
        }
        let mut s = self.status.lock();
        s.state = Some(h.state);
        s.faults = h.fault_names().collect();
        s.fwd_w = power::watts(pf) * k;
        (s.max_power_w, s.swr_backoff, s.swr_trip) = (cfg.max_power_w, cfg.swr_backoff, cfg.swr_trip);
        s.rev_w = power::watts(pr) * k;
        s.swr = power::swr(pf, pr);
        s.temp_c = temp;
        s.current_a = power::current_a(h.current);
        s.fifo = h.fifo;
        let keyed = matches!(h.state, TxState::Sequencing | TxState::Keyed | TxState::Ending | TxState::Tune);
        let keyed_changed = s.keyed != keyed;
        s.keyed = keyed;
        s.backoff_db = self.backoff_db;
        s.warning =
            if temp >= cfg.temp_warn_c { Some(format!("PA temperature {temp:.0} °C")) } else { s.warning.take() };
        if matches!(h.state, TxState::Idle | TxState::NotAllowed) {
            self.radio_ending = None;
        }
        self.last_hls = Some(h);
        // Keyed or let go: told now (CAT's programs, TCI), not at the next status publish up to 66 ms later.
        if keyed_changed {
            drop(s);
            self.notify.notify_waiters();
        }
    }

    fn publish(&mut self, now: Instant) {
        let refused = if self.sweep.is_some() { Some("an SWR sweep is running".into()) } else { self.refusal() };
        let refused_by_spec = self.sweep.is_none() && self.held().is_none() && self.spec_refusal().is_some();
        let io = *self.io.lock();
        let xv = xvtr(&self.cfg, &self.spec).map(|x| x.name.clone()).unwrap_or_default();
        let live = self.spectrum.take_live();
        let audio = (self.aspec.take(), self.aspec.fresh(now));
        let audio_sent =
            (self.aspec_sent.take().filter(|_| self.sent_differs), self.aspec_sent.fresh(now) && self.sent_differs);
        let audio_in = (self.aspec_in.take(), self.aspec_in.fresh(now));
        let mut s = self.status.lock();
        if let Some(v) = live {
            s.sent_spectrum = v;
        }
        // (the audio spectra: the latest while audio comes, none once it stops)
        let st = &mut *s;
        for (into, (v, fresh)) in [
            (&mut st.audio_spectrum, audio),
            (&mut st.audio_sent_spectrum, audio_sent),
            (&mut st.audio_in_spectrum, audio_in),
        ] {
            match v {
                Some(v) => *into = v,
                None if !fresh => into.clear(),
                None => {}
            }
        }
        s.refused = refused;
        s.refused_by_spec = refused_by_spec;
        s.freq_hz = self.spec.freq_hz;
        s.sweep = self.sweep.is_some();
        s.io = io;
        s.transverter = xv;
        // (between overs the next one's, so that a page can say beforehand what's too long for it; not a tune's)
        if matches!(self.phase, Phase::Idle) {
            s.timeout_s = self.timeout_s();
        }
        s.keyed_s = match &self.phase {
            Phase::Over(o) => now.duration_since(o.start).as_secs_f32(),
            Phase::Tune(t) => now.duration_since(*t).as_secs_f32(),
            Phase::Idle => 0.0,
        };
        s.cw_pending = match &self.phase {
            Phase::Over(Over { cw: Some(c), .. }) => c.text.len() as u32,
            _ => 0,
        };
        drop(s);
        self.notify.notify_waiters();
    }
}

/// The transmitter against a fake radio on this machine (127.0.0.1, ports 1024/1025): what it sends, and its
/// safety cuts. One test function, so the ports are bound once.
/// The power meter's peak (PEP): the forward detector is read every few milliseconds, and on speech or two tones each
/// reading lands anywhere on the envelope, from nothing to its peak. Shown is the highest of the last `PEP_HOLD`
/// (reflected and so the SWR from the same reading): steady on a steady signal, as a radio's PEP meter.
#[derive(Default)]
struct Pep(VecDeque<(Instant, u16, u16)>);

const PEP_HOLD: Duration = Duration::from_millis(300);

impl Pep {
    /// A reading (raw forward, reflected); the peak's pair now.
    fn push(&mut self, now: Instant, fwd: u16, rev: u16) -> (u16, u16) {
        while self.0.front().is_some_and(|(t, ..)| now.duration_since(*t) > PEP_HOLD) || self.0.len() >= 512 {
            self.0.pop_front();
        }
        self.0.push_back((now, fwd, rev));
        self.0.iter().max_by_key(|x| x.1).map(|x| (x.1, x.2)).unwrap_or((fwd, rev))
    }
}

/// Which readings the SWR protection judges by: those at the envelope's crest, within 1 dB of the recent peak (a
/// peak that halves every 2 s). The two detectors are read apart and the reflected one lags: on a keyed envelope's
/// edges (each CW element's, a voice's syllables) a pair reads as a mismatch it isn't, a 1.4:1 match as 13:1 on
/// the HL2 at 3.8 W; and a voice's syllables are all edge: judged down to 6 dB under the peak, a 1.55:1 match read
/// 2.4:1 and the back-off took 4 dB off every over. A real mismatch reads at the crest too, so it trips as ever;
/// one read only at a level under the peak waits for the peak to come down to it (about 0.7 s a dB), the
/// gateware's reflected-power trip acting all the while.
#[derive(Default)]
struct SwrGate {
    peak_w: f32,
    at: Option<Instant>,
}

impl SwrGate {
    fn judge(&mut self, now: Instant, fwd: u16, rev: u16) -> Option<f32> {
        let w = power::watts(fwd);
        let dt = self.at.map_or(0.0, |t| now.duration_since(t).as_secs_f32());
        self.at = Some(now);
        self.peak_w = (self.peak_w * 0.5f32.powf(dt / 2.0)).max(w);
        if w < self.peak_w * 0.8 {
            return None;
        }
        power::swr(fwd, rev)
    }
}

/// Within an over's SWR grace: keyed less than `grace_s` ago.
fn in_swr_grace(keyed_at: Option<Instant>, now: Instant, grace_s: f32) -> bool {
    keyed_at.is_some_and(|t| now.duration_since(t).as_secs_f32() < grace_s)
}

/// One over as the TX log keeps it (its summary at TX off, the session's history): what went out, where, how it
/// ended, and its readings while keyed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OverRecord {
    /// When it keyed (UTC, ms): with the radio's address, the over's identity.
    pub start_ms: i64,
    pub duration_s: f32,
    /// The radio's address (the server adds its MAC and name to the log).
    pub radio: String,
    pub freq_hz: f64,
    /// What it was: a data encoder's mode ("FT8", "RTTY"), "USB" and the other voice modes, "CW", "Tune", or a
    /// mode's "… test signal".
    pub mode: String,
    /// A data transmission's label ("FT8 on A"); empty otherwise.
    pub label: String,
    /// What a data transmission sent (as far as it went).
    pub text: String,
    /// Why it ended ("data sent", "PTT released", a trip's reason).
    pub result: String,
    /// Cut short by the transmitter (a trip, a fault, the lease), not ended as asked.
    pub cut: bool,
    /// The radio's faults seen while keyed.
    pub faults: Vec<String>,
    /// The drive: the radio's 4-bit and the digital (dB, ≤ 0); each the highest the over had (it may be changed while
    /// keyed).
    pub drive4: u8,
    pub drive_db: f32,
    /// A data transmission's own level (dB, ≤ 0); 0 otherwise.
    pub level_db: f32,
    /// PureSignal correcting.
    pub ps: bool,
    /// Forward power: the highest and the average reading while keyed (W, the band's meter calibration); the
    /// highest reflected.
    pub peak_w: f32,
    pub avg_w: f32,
    pub rev_w: f32,
    /// An amplifier's readings stand in for the radio's above while it transmitted (its name, "ACOM 700S"; empty: the
    /// radio's own throughout), and the radio's own highest output (its drive, W).
    pub amp: String,
    pub drive_w: f32,
    /// An ACOM amplifier's hottest (°C; 0: none reported).
    pub amp_temp_c: f32,
    /// VSWR: the worst and the average (readings with enough forward power to tell; 0: none).
    pub swr_max: f32,
    pub swr_avg: f32,
    /// The deepest back-off (dB, ≤ 0), the hottest PA (°C), the most PA current (A).
    pub backoff_db: f32,
    pub temp_c: f32,
    pub current_a: f32,
    /// The chain (none for CW and tune, NaN): the mic (a data transmission's waveform) peak per 20 ms block, the
    /// lowest, average and highest of those with audio; the output's peak (dBFS); the ALC's deepest cut (dB).
    pub mic_min: f32,
    pub mic_avg: f32,
    pub mic_max: f32,
    pub out_dbfs: f32,
    pub alc_db: f32,
    /// The over in `step_ms` steps from its key-down.
    pub step_ms: u32,
    pub series: Vec<OverBin>,
    /// The I/Q as sent (after Level, the back-off and PureSignal: the last the server has of it), its power
    /// spectrum averaged over the over: dB from a full-scale tone, `SPEC_POINTS` points from `SPEC_HZ` below the
    /// carrier to as far above. Empty: none sent (CW, tune).
    pub spectrum: Vec<f32>,
}

/// One step of an over: its highest and average forward power and highest reflected (W), worst VSWR (0: none), the
/// PA's current (A, the most) and temperature (°C), the back-off (dB, the deepest); the chain's highest output and
/// mic (dBFS) and the ALC's deepest cut (dB) (NaN: no chain block in it).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OverBin {
    pub fwd_w: f32,
    pub fwd_avg_w: f32,
    pub rev_w: f32,
    pub swr: f32,
    pub current_a: f32,
    pub temp_c: f32,
    /// An ACOM amplifier's temperature (°C; 0: none).
    pub amp_temp_c: f32,
    pub backoff_db: f32,
    pub out_dbfs: f32,
    pub mic_dbfs: f32,
    pub alc_db: f32,
    /// (status frames in it, for the average)
    pub frames: u32,
}

/// The as-sent spectrum: ±`SPEC_HZ` about the carrier in `SPEC_POINTS` points, from `SPEC_N`-point Hann FFTs.
pub const SPEC_HZ: f32 = 6_000.0;
pub const SPEC_POINTS: usize = 512;
const SPEC_N: usize = 4_096;
/// The log's steps.
pub const STEP_MS: u32 = 100;
/// At most this many steps (6 minutes at `STEP_MS`; a longer over's steps are made coarser).
const MAX_STEPS: usize = 3_600;

/// Where each over's record goes when it ends: every session listening.
pub type OverEvents = Arc<Mutex<Vec<tokio::sync::mpsc::UnboundedSender<Arc<OverRecord>>>>>;

/// The as-sent I/Q's spectrum, as it goes: power averaged over the over, and a quicker one for the live view.
struct SentSpectrum {
    fft: Arc<dyn rustfft::Fft<f32>>,
    win: Vec<f32>,
    buf: Vec<Complex32>,
    work: Vec<Complex32>,
    acc: Vec<f32>,
    n: u32,
    live: Vec<f32>,
    live_new: bool,
}

impl SentSpectrum {
    fn new() -> SentSpectrum {
        let win: Vec<f32> = (0..SPEC_N)
            .map(|i| (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / SPEC_N as f64).cos()) as f32)
            .collect();
        SentSpectrum {
            fft: rustfft::FftPlanner::new().plan_fft_forward(SPEC_N),
            win,
            buf: Vec::with_capacity(SPEC_N),
            work: vec![Complex32::default(); SPEC_N],
            acc: vec![0.0; SPEC_N],
            n: 0,
            live: vec![0.0; SPEC_N],
            live_new: false,
        }
    }

    fn reset(&mut self) {
        self.buf.clear();
        self.acc.fill(0.0);
        self.n = 0;
        self.live.fill(0.0);
        self.live_new = false;
    }

    fn feed(&mut self, x: &[Complex32]) {
        for &z in x {
            self.buf.push(z);
            if self.buf.len() == SPEC_N {
                for (w, (b, h)) in self.work.iter_mut().zip(self.buf.iter().zip(&self.win)) {
                    *w = b * h;
                }
                self.fft.process(&mut self.work);
                // (a full-scale tone: (N/2)² through the window: 0 dB)
                let norm = 1.0 / (SPEC_N as f32 / 2.0).powi(2);
                for (k, w) in self.work.iter().enumerate() {
                    let p = w.norm_sqr() * norm;
                    self.acc[k] += p;
                    self.live[k] = if self.n == 0 { p } else { self.live[k] + 0.4 * (p - self.live[k]) };
                }
                self.n += 1;
                self.live_new = true;
                self.buf.clear();
            }
        }
    }

    /// `p` (power by FFT bin) as `SPEC_POINTS` dB points across ±`SPEC_HZ` (each the strongest of its bins: a
    /// narrow tone keeps its height).
    fn points(p: &[f32], scale: f32) -> Vec<f32> {
        let bin = 48_000.0 / SPEC_N as f32;
        let half = (SPEC_HZ / bin).round() as i64;
        let per = (2 * half) as f32 / SPEC_POINTS as f32;
        (0..SPEC_POINTS)
            .map(|i| {
                let a = -half + (i as f32 * per) as i64;
                let b = (-half + ((i + 1) as f32 * per) as i64).max(a + 1);
                let m = (a..b).map(|k| p[k.rem_euclid(SPEC_N as i64) as usize]).fold(0f32, f32::max);
                10.0 * (m * scale + 1e-14).log10()
            })
            .collect()
    }

    fn average(&self) -> Vec<f32> {
        if self.n == 0 { Vec::new() } else { Self::points(&self.acc, 1.0 / self.n as f32) }
    }

    /// The live view, if it has moved since last asked.
    fn take_live(&mut self) -> Option<Vec<f32>> {
        std::mem::take(&mut self.live_new).then(|| Self::points(&self.live, 1.0))
    }
}

impl OverBin {
    /// Two steps as one (a long over's, coarser).
    fn merge(self, o: &OverBin) -> OverBin {
        let hi = |a: f32, b: f32| {
            if a.is_nan() {
                b
            } else if b.is_nan() {
                a
            } else {
                a.max(b)
            }
        };
        let lo = |a: f32, b: f32| {
            if a.is_nan() {
                b
            } else if b.is_nan() {
                a
            } else {
                a.min(b)
            }
        };
        let frames = self.frames + o.frames;
        OverBin {
            fwd_w: self.fwd_w.max(o.fwd_w),
            fwd_avg_w: if frames == 0 {
                0.0
            } else {
                (self.fwd_avg_w * self.frames as f32 + o.fwd_avg_w * o.frames as f32) / frames as f32
            },
            rev_w: self.rev_w.max(o.rev_w),
            swr: self.swr.max(o.swr),
            current_a: self.current_a.max(o.current_a),
            temp_c: self.temp_c.max(o.temp_c),
            amp_temp_c: self.amp_temp_c.max(o.amp_temp_c),
            backoff_db: self.backoff_db.min(o.backoff_db),
            out_dbfs: hi(self.out_dbfs, o.out_dbfs),
            mic_dbfs: hi(self.mic_dbfs, o.mic_dbfs),
            alc_db: lo(self.alc_db, o.alc_db),
            frames,
        }
    }
}

/// An over's record as it's made.
#[derive(Default)]
struct OverLog {
    rec: OverRecord,
    n: u32,
    fwd_sum: f32,
    swr_n: u32,
    swr_sum: f32,
    blocks: u32,
    mic_sum: f32,
}

impl OverLog {
    fn new(rec: OverRecord) -> OverLog {
        let nan = f32::NAN;
        OverLog {
            rec: OverRecord {
                step_ms: STEP_MS,
                mic_min: nan,
                mic_avg: nan,
                mic_max: nan,
                out_dbfs: nan,
                alc_db: nan,
                ..rec
            },
            ..Default::default()
        }
    }

    /// The step `t_ms` from key-down falls in. A long over's steps are made coarser (twice as long, pairs merged) as
    /// often as it takes to keep them within `MAX_STEPS`: every over is kept whole, a 6-minute one at `STEP_MS`.
    fn bin(&mut self, t_ms: u64) -> Option<&mut OverBin> {
        let mut i = (t_ms / self.rec.step_ms as u64) as usize;
        while i >= MAX_STEPS {
            let s = &mut self.rec.series;
            *s = s.chunks(2).map(|c| c.iter().skip(1).fold(c[0], |a, b| a.merge(b))).collect();
            self.rec.step_ms *= 2;
            i = (t_ms / self.rec.step_ms as u64) as usize;
        }
        let nan = f32::NAN;
        while self.rec.series.len() <= i {
            self.rec.series.push(OverBin { out_dbfs: nan, mic_dbfs: nan, alc_db: nan, ..Default::default() });
        }
        self.rec.series.get_mut(i)
    }

    /// A status frame while keyed: `fwd_w`, `rev_w` from the band's calibration.
    fn add(&mut self, t_ms: u64, h: &Hls1, fwd_w: f32, rev_w: f32, swr: Option<f32>, backoff_db: f32, temp_c: f32) {
        let r = &mut self.rec;
        if self.n == 0 {
            r.temp_c = temp_c;
        }
        self.n += 1;
        self.fwd_sum += fwd_w;
        r.peak_w = r.peak_w.max(fwd_w);
        r.rev_w = r.rev_w.max(rev_w);
        if let Some(s) = swr {
            r.swr_max = r.swr_max.max(s);
            self.swr_n += 1;
            self.swr_sum += s;
        }
        r.backoff_db = r.backoff_db.min(backoff_db);
        r.temp_c = r.temp_c.max(temp_c);
        r.current_a = r.current_a.max(power::current_a(h.current));
        for f in h.fault_names() {
            if !r.faults.iter().any(|x| x == f) {
                r.faults.push(f.to_string());
            }
        }
        let current = power::current_a(h.current);
        if let Some(b) = self.bin(t_ms) {
            b.fwd_w = b.fwd_w.max(fwd_w);
            b.fwd_avg_w += (fwd_w - b.fwd_avg_w) / (b.frames + 1) as f32;
            b.frames += 1;
            b.rev_w = b.rev_w.max(rev_w);
            if let Some(s) = swr {
                b.swr = b.swr.max(s);
            }
            b.current_a = b.current_a.max(current);
            b.temp_c = b.temp_c.max(temp_c);
            b.backoff_db = b.backoff_db.min(backoff_db);
        }
    }

    /// The radio's own output (the amplifier's drive, with one in line); an ACOM amplifier's temperature, and its name
    /// once its readings stood in for the power and SWR (`used`).
    fn amp(&mut self, t_ms: u64, radio_w: f32, amp: Option<&crate::amp::AmpNow>, used: bool) {
        self.rec.drive_w = self.rec.drive_w.max(radio_w);
        let Some(a) = amp else { return };
        if used && self.rec.amp.is_empty() {
            self.rec.amp = a.model.clone();
        }
        if a.temp_c > 0.0 {
            self.rec.amp_temp_c = self.rec.amp_temp_c.max(a.temp_c);
            if let Some(b) = self.bin(t_ms) {
                b.amp_temp_c = b.amp_temp_c.max(a.temp_c);
            }
        }
    }

    /// A chain block's meters.
    fn chain(&mut self, t_ms: u64, m: &TxMeters) {
        let r = &mut self.rec;
        let audio = m.mic_dbfs > -100.0;
        if audio {
            r.mic_min = if self.blocks == 0 { m.mic_dbfs } else { r.mic_min.min(m.mic_dbfs) };
            r.mic_max = if self.blocks == 0 { m.mic_dbfs } else { r.mic_max.max(m.mic_dbfs) };
            self.blocks += 1;
            self.mic_sum += m.mic_dbfs;
            r.mic_avg = self.mic_sum / self.blocks as f32;
        }
        if self.blocks > 0 {
            r.out_dbfs = if r.out_dbfs.is_nan() { m.out_dbfs } else { r.out_dbfs.max(m.out_dbfs) };
        }
        r.alc_db = if r.alc_db.is_nan() { m.alc_db } else { r.alc_db.min(m.alc_db) };
        if let Some(b) = self.bin(t_ms) {
            if audio {
                b.mic_dbfs = if b.mic_dbfs.is_nan() { m.mic_dbfs } else { b.mic_dbfs.max(m.mic_dbfs) };
                b.out_dbfs = if b.out_dbfs.is_nan() { m.out_dbfs } else { b.out_dbfs.max(m.out_dbfs) };
            }
            b.alc_db = if b.alc_db.is_nan() { m.alc_db } else { b.alc_db.min(m.alc_db) };
        }
    }

    /// Done: the averages in.
    fn finish(mut self) -> OverRecord {
        if self.n > 0 {
            self.rec.avg_w = self.fwd_sum / self.n as f32;
        }
        if self.swr_n > 0 {
            self.rec.swr_avg = self.swr_sum / self.swr_n as f32;
        }
        self.rec
    }
}

impl OverRecord {
    /// The log's line: "mic -6.0/-6.0/-6.0 dBFS (lowest/average/highest), out -0.5 dBFS, ALC none; peak 3.76 W
    /// (average 3.70 W, reflected 0.00 W), SWR 1.1 at most (1.1 average), back-off none, drive 15 at 0.0 dB,
    /// PA 39 °C, 0.99 A".
    pub fn summary(&self) -> String {
        let chain = if self.mic_max.is_finite() {
            let alc = if self.alc_db < -0.05 { format!("{:.1} dB", self.alc_db) } else { "none".into() };
            format!(
                "mic {:.1}/{:.1}/{:.1} dBFS (lowest/average/highest), out {:.1} dBFS, ALC {alc}; ",
                self.mic_min, self.mic_avg, self.mic_max, self.out_dbfs
            )
        } else {
            String::new()
        };
        let swr = if self.swr_max > 0.0 {
            format!("{:.1} at most ({:.1} average)", self.swr_max, self.swr_avg)
        } else {
            "—".into()
        };
        let bo = if self.backoff_db < -0.05 { format!("{:.1} dB", self.backoff_db) } else { "none".into() };
        format!(
            "{chain}peak {:.2} W (average {:.2} W, reflected {:.2} W), SWR {swr}, back-off {bo}, drive {} at {:.1} dB, PA {:.0} °C, {:.2} A",
            self.peak_w, self.avg_w, self.rev_w, self.drive4, self.drive_db, self.temp_c, self.current_a
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_voices_syllables_dont_read_as_a_mismatch() {
        use super::*;
        use hl2::power::raw_for_watts;
        // A 1.55:1 match (4.1 W out, 0.19 W back), speech: syllables of 120–250 ms, raised-cosine envelopes of
        // different heights, read every 10 ms; the reflected detector lags with a 60 ms time constant.
        let gamma2 = 0.19 / 4.1;
        let mut g = SwrGate::default();
        let t0 = Instant::now();
        let (mut t, mut rev_read, mut worst) = (0u64, 0f32, 0f32);
        for (k, (len, top)) in [(12, 4.1), (25, 3.0), (18, 4.0), (15, 2.2), (22, 3.6), (12, 4.1), (20, 1.5), (16, 3.9)]
            .iter()
            .cycle()
            .take(40)
            .enumerate()
        {
            for i in 0..len + 6 {
                let env =
                    if i < *len { (std::f32::consts::PI * i as f32 / *len as f32).sin().powi(2) * top } else { 0.0 };
                rev_read += (env * gamma2 - rev_read) * 0.15;
                if let Some(s) =
                    g.judge(t0 + Duration::from_millis(t * 10), raw_for_watts(env), raw_for_watts(rev_read))
                {
                    worst = worst.max(s);
                }
                t += 1;
            }
            let _ = k;
        }
        assert!(worst < 1.9, "worst {worst}: under the 2:1 back-off");
    }

    #[test]
    fn a_keyed_envelopes_edges_dont_read_as_a_mismatch_a_real_one_does() {
        use super::*;
        use hl2::power::raw_for_watts;
        // A 1.4:1 match at 3.8 W (0.11 W back), CW: every 10 ms a reading; on each element's falling edge the forward
        // detector falls at once and the reflected one lags two readings; spaces long and short, over 300 ms too.
        let (f, r) = (raw_for_watts(3.8), raw_for_watts(0.11));
        let mut g = SwrGate::default();
        let t0 = Instant::now();
        let mut t = 0u64;
        let mut worst = 0f32;
        let mut judged = 0;
        for (on, off) in [(6, 6), (18, 6), (6, 40), (18, 70), (6, 6), (6, 120), (18, 6)] {
            for i in 0..on + off {
                let (fw, rv) = if i < on {
                    (f, r)
                } else {
                    match i - on {
                        0 => (raw_for_watts(0.4), r),
                        1 => (raw_for_watts(0.12), r),
                        2 => (raw_for_watts(0.05), raw_for_watts(0.06)),
                        _ => (0, 0),
                    }
                };
                if let Some(s) = g.judge(t0 + Duration::from_millis(t * 10), fw, rv) {
                    worst = worst.max(s);
                    judged += 1;
                }
                t += 1;
            }
        }
        assert!(worst < 1.6 && judged >= 70, "worst {worst}, judged {judged}");
        // The same pair as one reading: what tripped before.
        assert!(power::swr(raw_for_watts(0.12), r).unwrap() > 3.0);
        // A real mismatch (3.8 W out, 1.5 W back): judged at once.
        let s = g.judge(t0 + Duration::from_millis(t * 10), f, raw_for_watts(1.5)).unwrap();
        assert!(s > 4.0, "{s}");
        // Steady at a quarter of the power after full: judged again within a few seconds.
        let q = raw_for_watts(0.9);
        let back =
            (1..600u64).find(|k| g.judge(t0 + Duration::from_millis((t + k) * 10), q, raw_for_watts(0.4)).is_some());
        assert!(back.is_some_and(|k| k <= 450), "{back:?}");
    }

    #[test]
    fn the_swr_doesnt_trip_in_an_overs_grace_and_does_after() {
        use super::*;
        let t = Instant::now();
        assert!(in_swr_grace(Some(t), t + Duration::from_millis(1900), 2.0));
        assert!(!in_swr_grace(Some(t), t + Duration::from_millis(2000), 2.0));
        assert!(!in_swr_grace(Some(t), t, 0.0), "no grace: trips at once");
        assert!(!in_swr_grace(None, t, 2.0));
        assert_eq!(TxConfig::default().swr_grace_s, 2.0);
        let mut c = TxConfig { swr_grace_s: 11.0, ..TxConfig::default() };
        c.sanitize();
        assert_eq!(c.swr_grace_s, 2.0);
    }

    #[test]
    fn an_overs_record_keeps_its_steps_and_the_spectrum_as_sent() {
        use super::*;
        // Steps: each frame in its step; a long over's pairs merged, the whole of it kept.
        let mut log = OverLog::new(OverRecord::default());
        let h = Hls1 {
            seq: 0,
            burst: 0,
            fifo: 0,
            state: TxState::Keyed,
            atu: 0,
            faults: 0,
            tick_now: 0,
            key_on_tick: 0,
            key_off_tick: 0,
            fwd: 0,
            rev: 0,
            temp: 0,
            current: 0,
            zero_filled: 0,
            late: 0,
            inputs: 0,
        };
        log.add(50, &h, 2.0, 0.1, Some(1.2), 0.0, 30.0);
        log.add(60, &h, 4.0, 0.2, Some(1.5), -1.0, 31.0);
        log.add(250, &h, 3.0, 0.0, None, 0.0, 32.0);
        assert_eq!(log.rec.series.len(), 3);
        let b = log.rec.series[0];
        assert_eq!(
            (b.fwd_w, b.fwd_avg_w, b.rev_w, b.swr, b.backoff_db, b.temp_c, b.frames),
            (4.0, 3.0, 0.2, 1.5, -1.0, 31.0, 2)
        );
        assert_eq!(log.rec.series[1].frames, 0, "a step without a frame stays empty");
        log.add(MAX_STEPS as u64 * 100 + 10, &h, 5.0, 0.0, None, 0.0, 33.0);
        assert_eq!(log.rec.step_ms, 200);
        assert!(log.rec.series.len() <= MAX_STEPS);
        let b = log.rec.series[0];
        assert_eq!((b.fwd_w, b.fwd_avg_w, b.frames), (4.0, 3.0, 2), "merged with the empty step");
        assert_eq!(log.rec.series[1].fwd_avg_w, 3.0);
        assert_eq!(log.rec.series.last().unwrap().fwd_w, 5.0);
        // An ACOM: its temperature each step; named once its readings stood in (transmitting), the radio's the drive.
        let mut amp = crate::amp::Status {
            link: crate::amp::Link::Up,
            model: "ACOM 700S".into(),
            state: crate::amp::State::Operate,
            temp_c: 40.0,
            ..Default::default()
        }
        .now(Instant::now(), true)
        .unwrap();
        log.amp(50, 4.5, Some(&amp), false);
        assert_eq!(
            (log.rec.amp.as_str(), log.rec.amp_temp_c, log.rec.series[0].amp_temp_c, log.rec.drive_w),
            ("", 40.0, 40.0, 4.5)
        );
        amp.temp_c = 41.0;
        log.amp(250, 3.0, Some(&amp), true);
        assert_eq!((log.rec.amp.as_str(), log.rec.amp_temp_c, log.rec.drive_w), ("ACOM 700S", 41.0, 4.5));
        let r = log.finish();
        assert_eq!((r.peak_w, r.swr_max, r.backoff_db, r.temp_c), (5.0, 1.5, -1.0, 33.0));
        assert!((r.avg_w - 3.5).abs() < 1e-6 && (r.swr_avg - 1.35).abs() < 1e-6);
        // Spectrum: a full-scale tone 1.5 kHz above the carrier is 0 dB there, far below elsewhere.
        let mut s = SentSpectrum::new();
        let x: Vec<Complex32> = (0..48_000)
            .map(|i| Complex32::from_polar(1.0, std::f32::consts::TAU * 1_500.0 * i as f32 / 48_000.0))
            .collect();
        for c in x.chunks(360) {
            s.feed(c);
        }
        let p = s.average();
        assert_eq!(p.len(), SPEC_POINTS);
        let at = |hz: f32| p[((hz + SPEC_HZ) / (2.0 * SPEC_HZ) * SPEC_POINTS as f32) as usize];
        assert!(at(1_500.0).abs() < 1.5, "{}", at(1_500.0));
        assert!(at(-1_500.0) < -100.0 && at(3_000.0) < -60.0, "{} {}", at(-1_500.0), at(3_000.0));
        assert!(s.take_live().is_some() && s.take_live().is_none());
        s.reset();
        assert!(s.average().is_empty());
    }

    #[test]
    fn corrupt_slow_adc_frames_are_known() {
        let f = |fwd, rev, temp, current| Hls1 {
            seq: 0,
            burst: 0,
            fifo: 0,
            state: TxState::Keyed,
            atu: 0,
            faults: 0,
            tick_now: 0,
            key_on_tick: 0,
            key_off_tick: 0,
            fwd,
            rev,
            temp,
            current,
            zero_filled: 0,
            late: 0,
            inputs: 0,
        };
        // (the frame .67 sent at a key-down: 6.9 W, a 267 °C PA)
        assert!(corrupt_adc(&f(3968, 3935, 3988, 4095)));
        // A real fault's readings: high power, an open load's reflection, a hot PA; but a possible temperature
        assert!(!corrupt_adc(&f(3968, 3935, 1500, 4095)));
        assert!(!corrupt_adc(&f(3968, 200, 3988, 4095)));
        assert!(!corrupt_adc(&f(1200, 40, 1005, 900)));
    }

    #[test]
    fn the_time_out_stays_inside_the_gateways_key_down_limit() {
        // (ten minutes by default; up to the hour a config allows with a 12-bit limit, 245 s with an 8-bit one)
        assert_eq!(TxConfig::default().timeout_s, 600);
        assert_eq!(effective_timeout_s(600, true), 600);
        assert_eq!(effective_timeout_s(3600, true), 3600);
        assert_eq!(effective_timeout_s(600, false), 245);
        assert_eq!(effective_timeout_s(180, false), 180);
    }

    #[test]
    fn a_config_from_a_file_is_put_in_range() {
        let mut c = TxConfig {
            swr_trip: f32::NAN,
            timeout_s: u32::MAX,
            max_power_w: 50.0,
            temp_trip_c: 60.0,
            ..TxConfig::default()
        };
        c.power_cal.insert("20m".into(), BandCal { meter_db: -30.0, drive_db: 0.0 });
        let what = c.sanitize();
        assert_eq!(what.len(), 4, "{what:?}");
        let d = TxConfig::default();
        assert_eq!((c.swr_trip, c.timeout_s, c.max_power_w), (d.swr_trip, d.timeout_s, d.max_power_w));
        assert_eq!(c.temp_trip_c, 60.0, "a good value stays");
        assert!(c.power_cal.is_empty());
        assert!(TxConfig::default().sanitize().is_empty());
    }

    #[test]
    fn power_calibration_checks() {
        let mut cal = std::collections::BTreeMap::new();
        cal.insert("20m".to_string(), BandCal { meter_db: 0.8, drive_db: -1.5 });
        assert!(TxConfig::check_power_cal(&cal).is_ok());
        cal.insert("20m".to_string(), BandCal { meter_db: 0.0, drive_db: 1.0 });
        assert!(TxConfig::check_power_cal(&cal).is_err(), "the drive's trim only cuts");
        cal.insert("20m".to_string(), BandCal { meter_db: 11.0, drive_db: 0.0 });
        assert!(TxConfig::check_power_cal(&cal).is_err());
        cal.clear();
        cal.insert("2m".to_string(), BandCal::default());
        assert!(TxConfig::check_power_cal(&cal).is_err());
    }

    #[test]
    fn a_transverter_takes_over_in_its_if() {
        let x = Transverter {
            name: "2m".into(),
            rf_hz: 144e6,
            if_hz: 28e6,
            width_hz: 2e6,
            rx_oc: 0x40,
            tx_oc: 0x41,
            max_drive: 4,
            pa: false,
        };
        let cfg = TxConfig { filter_board: FilterBoard::N2adr, transverters: vec![x], ..Default::default() };
        let mut s = TxSpec { freq_hz: 28.2e6, xvtr: Some("2m".into()), ..Default::default() };
        assert_eq!(xvtr(&cfg, &s).map(|x| x.name.as_str()), Some("2m"));
        // (the N2ADR board's pins are its own: the low-pass that passes the IF, whatever the transverter's)
        assert_eq!(tx_oc(&cfg, &s), Some(0x20));
        // Outside its IF, or not named: the band's.
        s.freq_hz = 14.2e6;
        assert!(xvtr(&cfg, &s).is_none());
        assert_eq!(tx_oc(&cfg, &s), Some(0x08));
        s.freq_hz = 28.2e6;
        s.xvtr = None;
        assert_eq!(tx_oc(&cfg, &s), Some(0x20));
        // The board's filter must still pass the IF.
        let cfg2 =
            TxConfig { transverters: vec![Transverter { if_hz: 30e6, ..cfg.transverters[0].clone() }], ..cfg.clone() };
        let s2 = TxSpec { freq_hz: 30.5e6, xvtr: Some("2m".into()), ..Default::default() };
        assert_eq!(tx_oc(&cfg2, &s2), None);
    }

    use super::*;

    /// Two tones 900 Hz apart, read every 4 ms (each reading anywhere on the envelope): the meter holds the peak,
    /// steady, with the reflected reading from the same moment; and it falls to nothing once RF stops.
    #[test]
    fn the_power_meter_shows_the_envelope_peak_steadily() {
        let mut p = Pep::default();
        let t0 = Instant::now();
        let mut shown = Vec::new();
        for n in 0..500u32 {
            let t = n as f64 * 0.004 + (n % 7) as f64 * 1.3e-4;
            let env = (std::f64::consts::PI * 900.0 * t).cos().abs();
            let fwd = (3000.0 * env) as u16;
            let (f, r) = p.push(t0 + Duration::from_secs_f64(t), fwd, fwd / 10);
            assert_eq!(r, f / 10, "reflected from the same reading");
            if n >= 75 {
                shown.push(f);
            }
        }
        let lo = *shown.iter().min().unwrap();
        assert!(lo >= 2850, "the peak held within 5 %: lowest shown {lo} of 3000");
        // Unkeyed: zeros only; gone within the hold.
        let end = 500.0 * 0.004;
        let mut last = u16::MAX;
        for n in 0..100u32 {
            let t = end + n as f64 * 0.004;
            last = p.push(t0 + Duration::from_secs_f64(t), 0, 0).0;
            if n as f64 * 0.004 > 0.31 {
                assert_eq!(last, 0, "still showing power {:.0} ms after it stopped", n as f64 * 4.0);
            }
        }
        assert_eq!(last, 0);
    }
    use std::net::{Ipv4Addr, UdpSocket};

    struct Dgram {
        flags: u8,
        format: u8,
        burst: u16,
        index: u32,
        keys: Vec<bool>,
        /// When it arrived, and (I/Q) which of its samples carry a signal.
        at: Instant,
        loud: Vec<bool>,
        /// The radio had TX allowed when it arrived (a real one drops it otherwise).
        allowed: bool,
        /// (I/Q) its largest magnitude.
        peak: f32,
        /// (I/Q) its samples.
        iq: Vec<(i16, i16)>,
    }

    /// The fake radio's ports: one test at a time.
    static FAKE_PORTS: Mutex<()> = Mutex::new(());

    /// The fake radio's data and command ports (the last test's fake lets go of them within ~100 ms of its end).
    fn fake_ports() -> (UdpSocket, UdpSocket) {
        let end = Instant::now() + Duration::from_secs(2);
        loop {
            match (UdpSocket::bind("127.0.0.1:1024"), UdpSocket::bind("127.0.0.1:1025")) {
                (Ok(d), Ok(c)) => return (d, c),
                _ if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
                _ => panic!("ports 1024 and 1025 free for the fake radio"),
            }
        }
    }

    struct Fake {
        tx: Tx,
        dgrams: Arc<Mutex<Vec<Dgram>>>,
        /// The fake radio answers with HLS1 while this is set.
        answering: Arc<AtomicBool>,
        /// Faults it reports (non-zero: it has dropped the burst, as the gateware does on a trip).
        faults: Arc<std::sync::atomic::AtomicU16>,
        /// With an underrun only, it stays keyed (the gateware riding through it).
        rides: Arc<AtomicBool>,
        /// The power meter: W at the digital full scale, and the SWR of what it's into (None: reads 0).
        load: Arc<Mutex<Option<(f32, f32)>>>,
        /// A tune carrier it reports (state Tune, 0.3 W) from when, and the SWR it reads at each time since (s).
        tune: Arc<Mutex<Option<(Instant, fn(f32) -> f32)>>>,
        /// How long it reports Ending after a burst's last datagram, as the gateware does (plays out its FIFO, holds,
        /// T/R off, `ptt_out_delay`); zero: Idle at once.
        linger: Arc<Mutex<Duration>>,
        writes: Receiver<Write>,
        gate: Arc<crate::KeyGate>,
        /// An ACOM amplifier as the transmitter sees it.
        amp: crate::amp::Shared,
        /// It stops the carrier (a tune's or a burst's) on its own, as on a reflected-power trip that leaves no fault:
        /// one report Ending, reflected near forward (its ramp down), then Idle.
        stops: Arc<AtomicBool>,
    }

    impl Fake {
        /// The 0x34 writes queued so far, the gated "on" as the ctl thread would write it.
        fn w34(&self) -> Vec<Write> {
            self.writes
                .try_iter()
                .filter_map(|w| match w.0 {
                    0x34 => Some(w),
                    crate::KEY_ON => Some((0x34, self.gate.on.load(Ordering::SeqCst))),
                    _ => None,
                })
                .collect()
        }
    }

    fn fake(data: UdpSocket) -> Fake {
        let stream = hl2::io::Stream::new(Ipv4Addr::LOCALHOST).unwrap();
        let (wtx, wrx) = crossbeam_channel::unbounded();
        let (htx, hrx) = crossbeam_channel::unbounded();
        let gate: Arc<crate::KeyGate> = Default::default();
        let amp: crate::amp::Shared = Default::default();
        let (tx, _t) = start(
            stream.sender().unwrap(),
            wtx,
            gate.clone(),
            hrx,
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
            0.0,
            Default::default(),
            Default::default(),
            amp.clone(),
            "test".into(),
            true,
        )
        .unwrap();
        let dgrams = Arc::new(Mutex::new(Vec::new()));
        let answering = Arc::new(AtomicBool::new(true));
        let faults: Arc<std::sync::atomic::AtomicU16> = Default::default();
        let rides = Arc::new(AtomicBool::new(false));
        let load: Arc<Mutex<Option<(f32, f32)>>> = Default::default();
        let tune: Arc<Mutex<Option<(Instant, fn(f32) -> f32)>>> = Default::default();
        let linger: Arc<Mutex<Duration>> = Default::default();
        let (d2, a2, f2, r2, l2, t2) =
            (dgrams.clone(), answering.clone(), faults.clone(), rides.clone(), load.clone(), tune.clone());
        let lg2 = linger.clone();
        let stops = Arc::new(AtomicBool::new(false));
        let st2 = stops.clone();
        // The radio's acknowledgement of each "on", 5 ms after the key (as the command thread would get it).
        let g2 = gate.clone();
        std::thread::spawn(move || {
            let mut seen = u32::MAX;
            loop {
                let e = g2.epoch.load(Ordering::SeqCst);
                if e != seen {
                    seen = e;
                    std::thread::sleep(Duration::from_millis(5));
                    g2.acked.store(e.wrapping_add(1), Ordering::SeqCst);
                }
                std::thread::sleep(Duration::from_millis(1));
                if Arc::strong_count(&g2) == 1 {
                    return;
                }
            }
        });
        let g3 = gate.clone();
        data.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
        std::thread::spawn(move || {
            let mut buf = [0u8; 2048];
            let mut burst = 0u16;
            let mut keyed = false;
            let mut level = 0f32;
            let mut next = Instant::now();
            let mut ended: Option<Instant> = None;
            let mut stopped = false;
            loop {
                let mut got = false;
                if let Ok(n) = data.recv(&mut buf) {
                    let d = &buf[..n];
                    if n >= 24 && &d[..4] == b"HLT1" {
                        let ns = u16::from_le_bytes([d[20], d[21]]) as usize;
                        let g = Dgram {
                            flags: d[18],
                            format: d[19],
                            burst: u16::from_le_bytes([d[22], d[23]]),
                            index: u32::from_le_bytes(d[8..12].try_into().unwrap()),
                            keys: (0..ns).map(|k| d[24 + 4 * k] & 1 == 1).collect(),
                            at: Instant::now(),
                            allowed: g3.open(),
                            peak: (0..ns)
                                .map(|k| {
                                    let i = i16::from_le_bytes([d[24 + 4 * k], d[25 + 4 * k]]) as f32;
                                    let q = i16::from_le_bytes([d[26 + 4 * k], d[27 + 4 * k]]) as f32;
                                    i.hypot(q)
                                })
                                .fold(0.0, f32::max),
                            iq: (0..ns)
                                .map(|k| {
                                    (
                                        i16::from_le_bytes([d[24 + 4 * k], d[25 + 4 * k]]),
                                        i16::from_le_bytes([d[26 + 4 * k], d[27 + 4 * k]]),
                                    )
                                })
                                .collect(),
                            loud: (0..ns)
                                .map(|k| {
                                    let i = i16::from_le_bytes([d[24 + 4 * k], d[25 + 4 * k]]) as i32;
                                    let q = i16::from_le_bytes([d[26 + 4 * k], d[27 + 4 * k]]) as i32;
                                    i.abs() + q.abs() > 300
                                })
                                .collect(),
                        };
                        burst = g.burst;
                        level = g.peak / 32_767.0;
                        keyed = g.flags & (proto::hlt1::LAST | proto::hlt1::ABORT) == 0;
                        ended = if keyed { None } else { Some(Instant::now()) };
                        d2.lock().push(g);
                        got = true;
                    }
                }
                // (ending: a report the moment it's over, as the gateware sends one on each change)
                let ending = ended.is_some_and(|t| t.elapsed() < *lg2.lock());
                let over_now = ended.is_some_and(|t| t.elapsed() >= *lg2.lock()) && !lg2.lock().is_zero();
                if over_now {
                    ended = None;
                }
                if a2.load(Ordering::Relaxed) && (got || over_now || Instant::now() >= next) {
                    next = Instant::now() + Duration::from_millis(if ending { 2 } else { 100 });
                    let fl = f2.load(Ordering::SeqCst);
                    let tuning = t2.lock().map(|(t0, f)| f(t0.elapsed().as_secs_f32()));
                    let (fwd, rev) = match tuning {
                        Some(swr) => {
                            let rho = (swr - 1.0) / (swr + 1.0);
                            (power::raw_for_watts(0.3), power::raw_for_watts(0.3 * rho * rho) + 2)
                        }
                        None => l2.lock().filter(|_| keyed).map_or((0, 2), |(w, swr)| {
                            let pf = w * level * level;
                            let rho = (swr - 1.0) / (swr + 1.0);
                            (power::raw_for_watts(pf), power::raw_for_watts(pf * rho * rho) + 2)
                        }),
                    };
                    let carrying = tuning.is_some() || (keyed && fl == 0);
                    let (mut fwd, mut rev) = (fwd, rev);
                    let stop_now = if st2.load(Ordering::SeqCst) && carrying {
                        let first = !stopped;
                        stopped = true;
                        if first {
                            (fwd, rev) = (power::raw_for_watts(0.25), power::raw_for_watts(0.24));
                        } else {
                            (fwd, rev) = (0, 2);
                        }
                        Some(if first { TxState::Ending } else { TxState::Idle })
                    } else {
                        stopped = false;
                        None
                    };
                    let h = Hls1 {
                        seq: 0,
                        burst,
                        fifo: 1_440,
                        state: if let Some(s) = stop_now {
                            s
                        } else if tuning.is_some() {
                            TxState::Tune
                        } else if keyed && (fl == 0 || fl == UNDERRUN && r2.load(Ordering::SeqCst)) {
                            TxState::Keyed
                        } else if ending {
                            TxState::Ending
                        } else {
                            TxState::Idle
                        },
                        atu: 0,
                        faults: fl,
                        tick_now: 0,
                        key_on_tick: 0,
                        key_off_tick: 0,
                        fwd,
                        rev,
                        temp: 1_005, // 30 °C
                        current: 0,
                        zero_filled: 0,
                        late: 0,
                        inputs: 0,
                    };
                    if htx.send(h).is_err() {
                        return;
                    }
                }
            }
        });
        Fake { tx, dgrams, answering, faults, rides, load, tune, linger, writes: wrx, gate, amp, stops }
    }

    impl Fake {
        /// Renew the lease every 100 ms for `d`.
        fn renew_for(&self, d: Duration) {
            let end = Instant::now() + d;
            while Instant::now() < end {
                let _ = self.tx.cmd.send(TxCmd::Renew);
                std::thread::sleep(Duration::from_millis(100));
            }
        }

        /// The last burst's key runs: (down, samples).
        fn key_runs(&self) -> Vec<(bool, usize)> {
            let g = self.dgrams.lock();
            let b = g.last().unwrap().burst;
            let mut runs: Vec<(bool, usize)> = Vec::new();
            for k in g.iter().filter(|d| d.burst == b && d.format == proto::hlt1::FORMAT_CW).flat_map(|d| d.keys.iter())
            {
                match runs.last_mut() {
                    Some(r) if r.0 == *k => r.1 += 1,
                    _ => runs.push((*k, 1)),
                }
            }
            runs
        }
    }

    /// A generic tuner's tune with the fake radio reading `swr` (at each time since the carrier started, s): how long
    /// the carrier was out, and what the tune came to; the lease renewed meanwhile.
    fn generic_tune(f: &Fake, swr: fn(f32) -> f32) -> (f32, TxStatus) {
        let status = || f.tx.status.lock().clone();
        f.tx.cmd.send(TxCmd::Atu(true)).unwrap();
        *f.tune.lock() = Some((Instant::now(), swr));
        let t1 = Instant::now();
        while (status().atu_busy || t1.elapsed() < Duration::from_millis(100)) && t1.elapsed() < Duration::from_secs(12)
        {
            let _ = f.tx.cmd.send(TxCmd::Renew);
            std::thread::sleep(Duration::from_millis(50));
        }
        let took = t1.elapsed().as_secs_f32();
        *f.tune.lock() = None;
        std::thread::sleep(Duration::from_millis(250));
        (took, status())
    }

    /// The reflected-power trips (raw) written in `0x36`, in order, each with whether the "on" of a key came after it.
    fn trips(f: &Fake) -> Vec<(u16, bool)> {
        let mut v: Vec<(u16, bool)> = Vec::new();
        for w in f.writes.try_iter() {
            match w.0 {
                0x36 => v.push(((w.1 >> 16 & 0xfff) as u16, false)),
                crate::KEY_ON => {
                    if let Some(l) = v.last_mut() {
                        l.1 = true;
                    }
                }
                _ => {}
            }
        }
        v
    }

    #[test]
    fn an_atu_tune_raises_the_reflected_trip_and_puts_it_back() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        // (a setting under what a tune needs: the default, 2 W, is over TUNE_TRIP_W and stays as it is)
        assert!(TxConfig::default().max_reflected_w >= TUNE_TRIP_W);
        let base = TxConfig { max_reflected_w: 1.0, ..TxConfig::default() };
        f.tx.cmd.send(TxCmd::Config(base.clone())).unwrap();
        let set = power::raw_for_watts(base.max_reflected_w);
        f.tx.cmd.send(TxCmd::Spec(TxSpec { freq_hz: 7.1e6, ..TxSpec::default() })).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let _ = trips(&f);
        // (the time-out is told before anything is sent: a page can say what's too long for it)
        let timeout = || f.tx.status.lock().timeout_s;
        let over = timeout();
        assert!(over >= 245, "{over}");

        // The first tune: the trip at TUNE_TRIP_W (no carrier measured yet) ahead of its "on", the setting once it's
        // over (before the key jack could key).
        let (_, st) = generic_tune(&f, |_| 1.2);
        assert!(st.atu.starts_with("tuned: SWR 1.2:1"), "{:?}", st.atu);
        let t = trips(&f);
        assert_eq!(t.first(), Some(&(power::raw_for_watts(TUNE_TRIP_W), true)), "{t:?}");
        assert_eq!(t.last(), Some(&(set, false)), "{t:?}");

        // A setting over what the tune needs stays as it is (never lowered).
        f.tx.cmd.send(TxCmd::Config(TxConfig { max_reflected_w: 3.0, ..base.clone() })).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let _ = trips(&f);
        let (_, st) = generic_tune(&f, |_| 1.2);
        assert!(st.atu.starts_with("tuned"), "{:?}", st.atu);
        let t = trips(&f);
        assert!(t.iter().filter(|x| x.1).all(|x| x.0 == power::raw_for_watts(3.0)), "{t:?}");
        f.tx.cmd.send(TxCmd::Config(base.clone())).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let _ = trips(&f);

        // A stronger tune carrier (the meter reading 10 dB more here: the fake's 0.3 W as 3 W): the next tune's trip
        // 1.5 times what the last read, 4.5 W.
        let mut cal = std::collections::BTreeMap::new();
        cal.insert("40m".to_string(), BandCal { meter_db: 10.0, drive_db: 0.0 });
        f.tx.cmd.send(TxCmd::Config(TxConfig { power_cal: cal, ..base.clone() })).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let _ = generic_tune(&f, |_| 1.2);
        let _ = trips(&f);
        let _ = generic_tune(&f, |_| 1.2);
        let t = trips(&f);
        let want = power::raw_for_watts(4.5 / 10.0);
        assert!(t.iter().any(|x| x.1 && x.0.abs_diff(want) <= 2), "{t:?} {want}");
        f.tx.cmd.send(TxCmd::Config(base.clone())).unwrap();
        std::thread::sleep(Duration::from_millis(100));

        // The Tune button and an over: the setting.
        let _ = trips(&f);
        f.tx.cmd.send(TxCmd::Tune(true)).unwrap();
        f.renew_for(Duration::from_millis(300));
        assert_eq!(timeout(), base.tune_timeout_s);
        f.tx.cmd.send(TxCmd::Tune(false)).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(timeout(), over, "the next over's, not the tune's");
        let t = trips(&f);
        assert!(t.iter().filter(|x| x.1).all(|x| x.0 == set), "{t:?}");
    }

    #[test]
    fn a_tune_or_over_the_radio_stops_on_its_own_ends_at_once_with_the_reason() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        // (a 1 W setting: the tune raises it to TUNE_TRIP_W, said in the reason)
        f.tx.cmd.send(TxCmd::Config(TxConfig { max_reflected_w: 1.0, ..TxConfig::default() })).unwrap();
        f.tx.cmd.send(TxCmd::Spec(TxSpec { freq_hz: 7.1e6, ..TxSpec::default() })).unwrap();
        std::thread::sleep(Duration::from_millis(200));

        // A tune the radio ramps down half a second in (a tuner switching, all of the carrier reflected), no fault: the
        // tune ends then, failed, saying so; not 6 s later as "didn't hold steady".
        let stops = f.stops.clone();
        let timer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(600));
            stops.store(true, Ordering::SeqCst);
        });
        let (took, st) = generic_tune(&f, |_| 1.2);
        timer.join().unwrap();
        f.stops.store(false, Ordering::SeqCst);
        assert!(
            st.atu.starts_with(
                "radio: stopped on reflected power over its trip (0.24 W reflected of 0.25 W; the trip 1.60 W)"
            ),
            "{:?}",
            st.atu
        );
        assert!(st.atu_failed && !st.keyed && took < 1.2, "{took} {st:?}");

        // Without a reflected reading to blame: said as it is.
        let stops = f.stops.clone();
        *f.tune.lock() = None;
        let timer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            stops.store(true, Ordering::SeqCst);
        });
        f.tx.cmd.send(TxCmd::Tune(true)).unwrap();
        *f.tune.lock() = Some((Instant::now(), |_| 1.0));
        f.renew_for(Duration::from_millis(900));
        timer.join().unwrap();
        *f.tune.lock() = None;
        f.stops.store(false, Ordering::SeqCst);
        let st = f.tx.status.lock().clone();
        assert!(!st.keyed, "{st:?}");
        assert!(st.reason.as_deref().is_some_and(|r| r.starts_with("radio: stopped")), "{:?}", st.reason);

        // A data transmission the radio stops mid-burst: failed at once with the reason.
        let mut ev = events(&f);
        *f.load.lock() = Some((5.0, 1.0));
        f.tx.cmd.send(TxCmd::Data(data_req(1, tone(5.0), Instant::now() + Duration::from_millis(300)))).unwrap();
        wait_for(&mut ev, 1, DataState::OnAir, 1.5);
        std::thread::sleep(Duration::from_millis(300));
        f.stops.store(true, Ordering::SeqCst);
        let e = wait_for(&mut ev, 1, DataState::Failed, 1.0);
        assert!(
            e.last().unwrap().reason.starts_with("radio: stopped on reflected power over its trip"),
            "{:?}",
            e.last()
        );
        f.stops.store(false, Ordering::SeqCst);
        // and one that ends as it should isn't taken for a stop
        f.tx.cmd.send(TxCmd::Data(data_req(2, tone(0.5), Instant::now() + Duration::from_millis(300)))).unwrap();
        let e = wait_for(&mut ev, 2, DataState::Done, 3.0);
        assert!(e.iter().all(|e| e.id != 2 || e.state != DataState::Failed), "{:?}", e.last());
    }

    #[test]
    fn a_generic_tuner() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        assert_eq!(TxConfig::default().atu, AtuKind::Generic);

        // Searching for a second (jumping between 5:1, over the SWR trip, and 1.6:1), then a match at 1.2:1: the carrier
        // stops about two seconds later, with nothing tripped or turned down on the way.
        let (took, st) =
            generic_tune(&f, |t| if t < 1.0 { if (t * 10.0) as u32 % 2 == 0 { 5.0 } else { 1.6 } } else { 1.2 });
        assert!(st.atu.starts_with("tuned: SWR 1.2:1") && !st.atu_failed, "{:?} {took} {st:?}", st.atu);
        assert!(st.atu_swr.is_some_and(|s| (s - 1.2).abs() < 0.05), "{:?}", st.atu_swr);
        assert!((3.0..4.5).contains(&took), "{took}");
        assert!(
            !st.keyed && !st.atu_busy && st.backoff_db == 0.0 && st.reason.as_deref() == Some("tune off"),
            "{st:?}"
        );

        // An amplifier saying it transmits but reading no SWR (bypassed, or too little through it for one), its reports
        // coming and going: the radio's SWR, steady at 1.2:1, is a match.
        let amp_reports = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let feeder = {
            let (a, run) = (f.amp.clone(), amp_reports.clone());
            std::thread::spawn(move || {
                let mut k = 0u32;
                while run.load(std::sync::atomic::Ordering::Relaxed) {
                    let st = crate::amp::Status {
                        link: crate::amp::Link::Up,
                        model: "ACOM 700S".into(),
                        state: crate::amp::State::Transmitting,
                        band: 1 << 5,
                        fwd_w: 0.0,
                        ..Default::default()
                    };
                    *a.lock() = if k % 3 == 0 { None } else { st.now(Instant::now(), true) };
                    k += 1;
                    std::thread::sleep(Duration::from_millis(100));
                }
                *a.lock() = None;
            })
        };
        let (took, st) = generic_tune(&f, |_| 1.2);
        amp_reports.store(false, std::sync::atomic::Ordering::Relaxed);
        feeder.join().unwrap();
        assert!(st.atu.starts_with("tuned: SWR 1.2:1") && !st.atu_failed, "{:?} {took} {st:?}", st.atu);

        // Steady over the maximum (1.3): on until the longest time (3 s here), then given up, saying where it settled.
        f.tx.cmd.send(TxCmd::Config(TxConfig { atu_max_s: 3.0, ..TxConfig::default() })).unwrap();
        let (took, st) = generic_tune(&f, |_| 2.5);
        assert_eq!(st.atu, "no match in 3 s: the SWR settled at 2.5:1, over the 1.3:1 wanted");
        assert!(st.atu_failed && st.atu_swr.is_some_and(|s| (s - 2.5).abs() < 0.05));
        assert!((2.9..3.6).contains(&took) && !st.keyed, "{took}");
        // A higher maximum takes it.
        f.tx.cmd.send(TxCmd::Config(TxConfig { atu_max_swr: 3.0, ..TxConfig::default() })).unwrap();
        let (took, st) = generic_tune(&f, |_| 2.5);
        assert!(st.atu.starts_with("tuned: SWR 2.5:1") && took < 3.2 && !st.atu_failed, "{:?} {took}", st.atu);

        // Never steady: given up at the longest time.
        f.tx.cmd.send(TxCmd::Config(TxConfig { atu_max_s: 3.0, ..TxConfig::default() })).unwrap();
        let (_, st) = generic_tune(&f, |t| 1.5 + (t * 3.0).sin().abs() * 2.0);
        assert!(st.atu.starts_with("gave up after 3 s: the SWR didn't hold steady") && st.atu_failed, "{:?}", st.atu);

        // None: refused, nothing keyed.
        f.tx.cmd.send(TxCmd::Config(TxConfig { atu: AtuKind::None, ..TxConfig::default() })).unwrap();
        f.tx.cmd.send(TxCmd::Atu(true)).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let st = f.tx.status.lock().clone();
        assert!(
            !st.keyed && !st.atu_busy && st.reason.as_deref().is_some_and(|r| r.contains("no antenna tuner")),
            "{st:?}"
        );
    }

    #[test]
    fn a_two_tone_starts_with_its_first_tone_alone() {
        // half a second of the first tone alone (an ACOM counts it), then the second rises smoothly to full
        assert_eq!(second_tone_gain(0), 0.0);
        assert_eq!(second_tone_gain(TONE_LEAD - 1), 0.0);
        let rise: Vec<f32> = (TONE_LEAD..TONE_LEAD + TONE_RISE).map(second_tone_gain).collect();
        assert!(rise.windows(2).all(|w| w[1] >= w[0]), "rises without a step back");
        assert!(rise.windows(2).all(|w| w[1] - w[0] < 0.01), "no click");
        assert!(rise[0] < 0.01 && *rise.last().unwrap() > 0.99);
        assert_eq!(second_tone_gain(TONE_LEAD + TONE_RISE), 1.0);
        assert_eq!(second_tone_gain(usize::MAX), 1.0);
    }

    #[test]
    fn the_two_tone_needs_no_microphone() {
        // PTT with the test signal on and not one frame of mic audio (the mic off): the two tones go out for the whole
        // over, at their level, with no gap, then end as an over does.
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        let test = TestSignal { f1: 700.0, f2: Some(1_900.0), level_db: -6.0, processed: false };
        f.tx.cmd.send(TxCmd::Spec(TxSpec { test: Some(test), ..TxSpec::default() })).unwrap();
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        f.renew_for(Duration::from_millis(1_500));
        f.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
        f.renew_for(Duration::from_millis(400));
        let st = f.tx.status.lock().clone();
        assert!(!st.keyed && st.reason.as_deref() == Some("PTT released"), "{st:?}");
        let g = f.dgrams.lock();
        let iq: Vec<&Dgram> = g.iter().filter(|d| d.format == proto::hlt1::FORMAT_IQ).collect();
        let n: usize = iq.iter().map(|d| d.iq.len()).sum();
        assert!(n >= 48 * 1_400, "{n} samples for a 1.5 s over");
        // (past the chain's start, before its end) every datagram carries the tones: a peak near the level's, none silent
        let mid = &iq[iq.len() / 5..iq.len() * 3 / 4];
        let peaks: Vec<f32> = mid.iter().map(|d| d.peak).collect();
        assert!(peaks.iter().all(|&p| p > 3_000.0), "a quiet datagram mid-over: {peaks:?}");
        assert!(iq.last().unwrap().flags & proto::hlt1::LAST != 0);
    }

    /// A tune the fake radio reads as steady at 1.2:1, while `go` runs (renewing the lease if `renew`), until the tune
    /// ends: how long it ran (s), from when `go` was done.
    fn auto_tune(f: &Fake, renew: bool, go: impl FnOnce()) -> f32 {
        go();
        *f.tune.lock() = Some((Instant::now(), |_| 1.2));
        let t0 = Instant::now();
        while (f.tx.status.lock().atu_busy || t0.elapsed() < Duration::from_millis(150))
            && t0.elapsed() < Duration::from_secs(10)
        {
            if renew {
                let _ = f.tx.cmd.send(TxCmd::Renew);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        *f.tune.lock() = None;
        t0.elapsed().as_secs_f32()
    }

    /// The I/Q datagrams sent since `t`.
    fn iq_since(f: &Fake, t: Instant) -> usize {
        f.dgrams.lock().iter().filter(|d| d.at >= t && d.format == proto::hlt1::FORMAT_IQ).count()
    }

    #[test]
    fn an_instant_tune_waits_for_the_amplifier_to_reach_the_band() {
        // (the amplifier follows the frequency as the tune does: still moving when the second is up, the tune waits for it
        // rather than being dropped)
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        let status = || f.tx.status.lock().clone();
        let amp = |band_hz: f64, moving: bool| {
            let st = crate::amp::Status {
                link: crate::amp::Link::Up,
                model: "ACOM 700S".into(),
                state: crate::amp::State::Operate,
                band: 1 << crate::amp::band_of(band_hz).unwrap(),
                ..Default::default()
            };
            *f.amp.lock() = st.now(Instant::now(), true).map(|n| crate::amp::AmpNow { moving, standby: false, ..n });
        };
        let spec = |mhz: f64| TxCmd::Spec(TxSpec { freq_hz: mhz * 1e6, ..TxSpec::default() });
        f.tx.cmd
            .send(TxCmd::Config(TxConfig {
                atu_auto: AtuAuto::Instant,
                amp_tune: AmpTune::Through,
                ..TxConfig::default()
            }))
            .unwrap();
        amp(7.1e6, false);
        f.tx.cmd.send(spec(7.1)).unwrap();
        // (a band the tuner's taken to be on: a tune there first)
        let took = auto_tune(&f, true, || f.tx.cmd.send(TxCmd::Atu(true)).unwrap());
        assert!(status().atu.starts_with("tuned"), "{:?} {took}", status().atu);
        f.tx.cmd.send(spec(14.1)).unwrap();
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(2_000) {
            amp(7.1e6, true);
            let _ = f.tx.cmd.send(TxCmd::Renew);
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!status().atu_busy, "the amplifier still moving: not yet");
        let t1 = Instant::now();
        while !status().atu_busy && t1.elapsed() < Duration::from_millis(1_500) {
            amp(14.1e6, false);
            let _ = f.tx.cmd.send(TxCmd::Renew);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            status().atu_busy && status().on_air.map(|o| o.freq_hz) == Some(14.1e6),
            "a tune once it's there: {:?}",
            status()
        );
        f.tx.cmd.send(TxCmd::Atu(false)).unwrap();
    }

    /// "Match my voice" from the command to the status: started, it hears the microphone while rehearsing until it
    /// has its speech (nothing sent to the radio), then the status holds the correction and a count of results;
    /// cancelled, it stops; nothing starts it but the command.
    #[test]
    fn matching_the_voice_reports_in_the_status() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        let status = || f.tx.status.lock().clone();
        let wait = |what: &str, ok: &dyn Fn() -> bool| {
            let t0 = Instant::now();
            while !ok() {
                assert!(t0.elapsed() < Duration::from_secs(10), "{what}: {:?}", status().voice_match);
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let need = dsp::voicematch::NEED_S;
        assert_eq!(status().voice_match, dsp::tx::VoiceMatchState { need_s: need, ..Default::default() });
        let mut seed = 11u64;
        let mut noise = move || -> Vec<f32> {
            (0..BLOCK)
                .map(|_| {
                    seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                    ((seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.2
                })
                .collect()
        };
        let sent = f.dgrams.lock().len();
        f.tx.cmd.send(TxCmd::Spec(TxSpec::default())).unwrap();
        f.tx.cmd.send(TxCmd::Rehearse(true)).unwrap();
        for _ in 0..100 {
            f.tx.cmd.send(TxCmd::Audio(noise())).unwrap();
        }
        std::thread::sleep(Duration::from_millis(200));
        assert!(!status().voice_match.running && status().voice_match.done == 0, "started by itself");
        // Started: five seconds of audio, five of speech.
        f.tx.cmd.send(TxCmd::VoiceMatch(true)).unwrap();
        wait("started", &|| status().voice_match.running);
        for _ in 0..250 {
            f.tx.cmd.send(TxCmd::Audio(noise())).unwrap();
        }
        wait("five seconds", &|| status().voice_match.speech_s > 4.9);
        // Cancelled, and started again: the count of results unchanged until one finishes.
        f.tx.cmd.send(TxCmd::VoiceMatch(false)).unwrap();
        wait("cancelled", &|| !status().voice_match.running);
        assert!(
            status().voice_match.speech_s == 0.0
                && status().voice_match.done == 0
                && status().voice_match.gains.is_none()
        );
        f.tx.cmd.send(TxCmd::VoiceMatch(true)).unwrap();
        for _ in 0..(need as usize * 50 + 100) {
            f.tx.cmd.send(TxCmd::Audio(noise())).unwrap();
        }
        wait("finished", &|| status().voice_match.done == 1);
        let vm = status().voice_match;
        assert!(!vm.running && vm.gains.is_some_and(|g| g[9] == 0.0 && g[8] < g[3]), "{vm:?}");
        f.tx.cmd.send(TxCmd::Rehearse(false)).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(f.dgrams.lock().len(), sent, "rehearsing sent something to the radio");
        // The result stays.
        assert_eq!(status().voice_match, vm);
    }

    #[test]
    fn a_band_change_before_any_transmission_tunes_once_the_page_has_opened() {
        // (after a restart: the page opens on 7 MHz, nothing sent; the operator moves to 14 MHz)
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        let status = || f.tx.status.lock().clone();
        let test = TestSignal { f1: 1_000.0, f2: None, level_db: -10.0, processed: false };
        let spec = |mhz: f64| TxCmd::Spec(TxSpec { freq_hz: mhz * 1e6, test: Some(test.clone()), ..TxSpec::default() });
        f.tx.cmd.send(TxCmd::Config(TxConfig { atu_auto: AtuAuto::Instant, ..TxConfig::default() })).unwrap();
        f.tx.cmd.send(spec(14.2)).unwrap();
        std::thread::sleep(Duration::from_millis(90));
        f.tx.cmd.send(spec(7.1)).unwrap();
        f.renew_for(atu::OPENING + Duration::from_millis(200));
        assert!(!status().atu_busy && !status().keyed, "the page opening: no tune");
        f.tx.cmd.send(spec(14.1)).unwrap();
        let took = auto_tune(&f, true, || f.renew_for(Duration::from_millis(1_200)));
        assert!(
            status().atu.starts_with("tuned") && status().on_air.map(|o| o.freq_hz) == Some(14.1e6),
            "{:?} {took}",
            status()
        );
    }

    #[test]
    fn auto_tuning_on_a_band_change() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        let status = || f.tx.status.lock().clone();
        // (with a test signal: an over sends I/Q without mic audio)
        let test = TestSignal { f1: 1_000.0, f2: None, level_db: -10.0, processed: false };
        let spec = |mhz: f64| TxCmd::Spec(TxSpec { freq_hz: mhz * 1e6, test: Some(test.clone()), ..TxSpec::default() });
        assert_eq!(TxConfig::default().atu_auto, AtuAuto::None);
        f.tx.cmd.send(TxCmd::Config(TxConfig { atu_auto: AtuAuto::PrePtt, ..TxConfig::default() })).unwrap();

        // A page opening (a default frequency, then its own on another band) changes no band: nothing has been sent yet.
        f.tx.cmd.send(TxCmd::Config(TxConfig { atu_auto: AtuAuto::Instant, ..TxConfig::default() })).unwrap();
        f.tx.cmd.send(spec(14.2)).unwrap();
        std::thread::sleep(Duration::from_millis(90));
        f.tx.cmd.send(spec(7.1)).unwrap();
        f.renew_for(Duration::from_millis(1_500));
        assert!(!status().atu_busy && !status().keyed, "a page opening: no tune");
        f.tx.cmd.send(TxCmd::Config(TxConfig { atu_auto: AtuAuto::PrePtt, ..TxConfig::default() })).unwrap();

        // Pre-PTT. The first transmission is on the band the tuner's taken to be on: PTT keys at once.
        f.tx.cmd.send(spec(7.1)).unwrap();
        let t = Instant::now();
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        f.renew_for(Duration::from_millis(400));
        assert!(!status().atu_busy && iq_since(&f, t) > 0, "keyed at once");
        f.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
        f.renew_for(Duration::from_millis(400));

        // A new band: PTT tunes first (the over waits), then the over goes out.
        f.tx.cmd.send(spec(14.1)).unwrap();
        let took = auto_tune(&f, true, || f.tx.cmd.send(TxCmd::Ptt(true)).unwrap());
        assert!(
            status().atu.starts_with("tuned: SWR 1.2:1") && (2.0..4.0).contains(&took),
            "{:?} {took}",
            status().atu
        );
        let t = Instant::now();
        f.renew_for(Duration::from_millis(400));
        assert!(status().ptt && iq_since(&f, t) > 0, "the over after the tune: {:?}", status());
        f.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
        f.renew_for(Duration::from_millis(400));
        // The same band again: no tune.
        let t = Instant::now();
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        f.renew_for(Duration::from_millis(400));
        assert!(!status().atu_busy && iq_since(&f, t) > 0);
        f.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
        f.renew_for(Duration::from_millis(400));

        // Let go during the tune: the tune stops, and no over follows.
        f.tx.cmd.send(spec(21.1)).unwrap();
        f.tx.cmd.send(TxCmd::PttAuto(true)).unwrap();
        f.renew_for(Duration::from_millis(500));
        assert!(status().atu_busy && status().atu == "tuning first: a new band", "{:?}", status().atu);
        let t = Instant::now();
        f.tx.cmd.send(TxCmd::PttAuto(false)).unwrap();
        f.renew_for(Duration::from_millis(500));
        assert!(
            !status().atu_busy && !status().keyed && status().atu == "stopped" && iq_since(&f, t) == 0,
            "{:?}",
            status()
        );

        // A data transmission on another band (the transmitter on 21 MHz, tuned there now): tuned at its own frequency
        // with no lease, then sent late, part way in; the transmitter's frequency back after.
        let mut ev = events(&f);
        let at = Instant::now() + Duration::from_millis(300);
        let took = auto_tune(&f, false, || {
            f.tx.cmd.send(TxCmd::Data(DataReq { freq_hz: 10.136e6, ..data_req(7, tone(4.0), at) })).unwrap()
        });
        assert!(status().atu.starts_with("tuned"), "{:?} {took}", status().atu);
        let seen = wait_for(&mut ev, 7, DataState::Done, 4.0);
        let start = seen.iter().find_map(|e| e.start).unwrap();
        assert!(start > at + Duration::from_secs(2), "started {:?} after its time", start - at);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(status().on_air.map(|o| o.freq_hz), Some(10.136e6), "(the data transmission's)");
        f.tx.cmd.send(TxCmd::Tune(true)).unwrap();
        f.renew_for(Duration::from_millis(200));
        assert_eq!(status().on_air.map(|o| o.freq_hz), Some(21.1e6), "the transmitter's own frequency back");
        f.tx.cmd.send(TxCmd::Tune(false)).unwrap();
        f.renew_for(Duration::from_millis(300));

        // Instant: a second after the band changes, a tune of its own; moving within the band doesn't; clicking through
        // bands tunes only the last; coming back to the band tuned before the second is up tunes none.
        f.tx.cmd.send(TxCmd::Config(TxConfig { atu_auto: AtuAuto::Instant, ..TxConfig::default() })).unwrap();
        f.tx.cmd.send(spec(28.1)).unwrap();
        f.renew_for(Duration::from_millis(800));
        assert!(!status().atu_busy, "not yet");
        let took = auto_tune(&f, true, || f.renew_for(Duration::from_millis(400)));
        assert!(status().atu.starts_with("tuned") && took > 1.5, "{:?} {took}", status().atu);
        f.tx.cmd.send(spec(28.4)).unwrap();
        f.renew_for(Duration::from_millis(1_500));
        assert!(!status().atu_busy && !status().keyed);
        f.tx.cmd.send(spec(3.6)).unwrap();
        f.renew_for(Duration::from_millis(600));
        f.tx.cmd.send(spec(7.1)).unwrap();
        f.renew_for(Duration::from_millis(800));
        assert!(!status().atu_busy, "the second starts again at each change");
        let took = auto_tune(&f, true, || f.renew_for(Duration::from_millis(400)));
        assert!(
            status().atu.starts_with("tuned") && status().on_air.map(|o| o.freq_hz) == Some(7.1e6),
            "{:?} {took}",
            status()
        );
        f.tx.cmd.send(spec(14.1)).unwrap();
        f.renew_for(Duration::from_millis(300));
        f.tx.cmd.send(spec(7.15)).unwrap();
        f.renew_for(Duration::from_millis(1_500));
        assert!(!status().atu_busy && !status().keyed, "back on the tuned band in time: none");
        // Off the bands (19 MHz): none, by itself or before transmitting; and back on the band tuned before, none.
        f.tx.cmd.send(spec(19.0)).unwrap();
        f.renew_for(Duration::from_millis(1_500));
        assert!(!status().atu_busy && !status().keyed, "19 MHz: no tune");
        f.tx.cmd.send(TxCmd::Config(TxConfig { atu_auto: AtuAuto::PrePtt, ..TxConfig::default() })).unwrap();
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        f.renew_for(Duration::from_millis(400));
        assert!(
            !status().atu_busy && !status().keyed && status().reason.is_some_and(|r| r.contains("outside the bands")),
            "{:?}",
            status()
        );
        f.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
        f.tx.cmd.send(spec(7.12)).unwrap();
        let t = Instant::now();
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        f.renew_for(Duration::from_millis(400));
        assert!(!status().atu_busy && iq_since(&f, t) > 0, "7 MHz is still tuned: keyed at once");
        f.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
        f.renew_for(Duration::from_millis(300));
    }

    #[test]
    fn a_tune_has_its_bands_filter_before_it_keys() {
        // An N2ADR board: Tune, and a Pre-PTT tune at a decoder's frequency on another band, each with that band's
        // low-pass written before the key; the transmitter's own back after.
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        let cfg = TxConfig { filter_board: FilterBoard::N2adr, atu_auto: AtuAuto::PrePtt, ..TxConfig::default() };
        let code = |hz: f64| oc::tx_code(FilterBoard::N2adr, &cfg.oc, hz, None).unwrap() as u32;
        assert_ne!(code(3.6e6), code(21.1e6));
        f.tx.cmd.send(TxCmd::Config(cfg.clone())).unwrap();
        f.tx.cmd.send(TxCmd::Spec(TxSpec { freq_hz: 21.1e6, ..TxSpec::default() })).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let filter_at_key = |w: &[Write]| {
            let key = w.iter().position(|x| x.0 == crate::KEY_ON).expect("keyed");
            w[..key].iter().rev().find(|x| x.0 == 0x35).map(|x| x.1 & 0x7f)
        };

        // (written when the frequency was set, or again at the key: the last before the key is what it keys with)
        f.tx.cmd.send(TxCmd::Tune(true)).unwrap();
        f.renew_for(Duration::from_millis(300));
        f.tx.cmd.send(TxCmd::Tune(false)).unwrap();
        f.renew_for(Duration::from_millis(300));
        let w: Vec<Write> = f.writes.try_iter().collect();
        assert_eq!(filter_at_key(&w), Some(code(21.1e6)), "Tune: 15 m's low-pass");

        let mut ev = events(&f);
        let at = Instant::now() + Duration::from_millis(300);
        auto_tune(&f, false, || {
            f.tx.cmd.send(TxCmd::Data(DataReq { freq_hz: 3.573e6, ..data_req(9, tone(3.0), at) })).unwrap()
        });
        wait_for(&mut ev, 9, DataState::Done, 4.0);
        f.renew_for(Duration::from_millis(200));
        let w: Vec<Write> = f.writes.try_iter().collect();
        assert_eq!(filter_at_key(&w), Some(code(3.6e6)), "the tune at the decoder's frequency: 80 m's low-pass");
        assert_eq!(w.iter().rev().find(|x| x.0 == 0x35).map(|x| x.1 & 0x7f), Some(code(21.1e6)), "15 m's back after");
    }

    /// RADE through the transmitter (its encoder as slow as a Raspberry Pi 4's, slower: 15 ms a frame, on its own
    /// thread): refused with no callsign it can send; keyed, the modem starts about 200 ms after the first microphone
    /// audio and never pauses, a microphone that stops (300 ms) filled with silence and
    /// counted; released, the speech in hand, the end-of-over frame and the chain's tail are sent (none of it cut),
    /// then the last flag; the over logged as RADE with the callsign; its peaks near full scale.
    #[test]
    fn a_rade_over_with_a_fake_radio() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        let status = || f.tx.status.lock().clone();
        let (otx, mut overs) = tokio::sync::mpsc::unbounded_channel();
        f.tx.overs.lock().push(otx);
        crate::radetx::SLOW_US.store(15_000, Ordering::Relaxed);
        let spec = |call: &str| TxSpec {
            rade: true,
            call: call.into(),
            params: TxParams::data(dsp::tx::TxMode::DigU),
            ..TxSpec::default()
        };
        for bad in ["", "M9PSY/PORTABLE"] {
            f.tx.cmd.send(TxCmd::Spec(spec(bad))).unwrap();
            f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
            std::thread::sleep(Duration::from_millis(50));
            assert!(
                !status().ptt && status().reason.as_deref().is_some_and(|r| r.contains("callsign")),
                "{bad:?}: {:?}",
                status().reason
            );
        }
        assert!(f.dgrams.lock().is_empty(), "nothing sent");

        f.tx.cmd.send(TxCmd::Spec(spec("m9psy"))).unwrap();
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        let starved0 = status().starved;
        let t0 = Instant::now();
        let voice = |i: usize| -> Vec<f32> {
            (0..960)
                .map(|k| 0.2 * ((i * 960 + k) as f32 * 0.04).sin() * ((i * 960 + k) as f32 * 0.0011).sin())
                .collect()
        };
        let mut first = None;
        for i in 0..100 {
            // (silent from 0.8 s to 1.1 s: the page's audio held up)
            if !(40..55).contains(&i) {
                f.tx.cmd.send(TxCmd::Audio(voice(i))).unwrap();
            }
            f.tx.cmd.send(TxCmd::Renew).unwrap();
            let next = t0 + Duration::from_millis(20 * (i as u64 + 1));
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
            if first.is_none() && !f.dgrams.lock().is_empty() {
                first = Some(t0.elapsed());
            }
        }
        let first = first.unwrap();
        assert!(
            first >= Duration::from_millis(180) && first < Duration::from_millis(320),
            "first sent {first:?} after the first audio"
        );
        let starved = status().starved - starved0;
        // (the gap, less what the lead had in hand when it began, is filled: 100 to 300 ms, a block over)
        assert!(
            starved >= 5 * 960 && starved <= 16 * 960,
            "{starved} samples filled ({:.0} ms)",
            starved as f64 / 48.0
        );
        let at_release = f.dgrams.lock().len();
        f.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
        f.renew_for(Duration::from_millis(900));
        let g = f.dgrams.lock();
        let b = g.last().unwrap().burst;
        let over: Vec<&Dgram> = g.iter().filter(|d| d.burst == b).collect();
        assert!(over.windows(2).all(|w| w[1].index == w[0].index + 360), "contiguous");
        let last = over.last().unwrap();
        assert!(last.flags & proto::hlt1::LAST != 0 && last.flags & proto::hlt1::ABORT == 0);
        // (sent at the radio's pace: never a datagram more than ~40 ms late, so its FIFO never ran dry)
        let lates = over.windows(2).filter(|w| w[1].at.duration_since(w[0].at) > Duration::from_millis(40)).count();
        assert_eq!(lates, 0, "the modem paused");
        // after the release: at least the end-of-over frame (1152 at 8 kHz), its silence and the chain's tail; at
        // most a modem frame's speech in hand besides
        let after: usize = g[at_release..].iter().map(|d| d.keys.len()).sum();
        let tail = TxChain::new(crate::radetx::chain_params(dsp::tx::TxMode::DigU)).delay();
        let least = 1_152 * 6 + RADE_TAIL + tail + dsp::tx::RAMP;
        assert!(after >= least, "{after} samples after release, under {least}");
        assert!(after <= least + 2 * 5_760 + 3 * 960, "{after} samples after release");
        let peak = over.iter().map(|d| d.peak).fold(0f32, f32::max) / 32_767.0;
        assert!(peak > 0.85, "peak {peak}");
        drop(g);
        assert!(!status().ptt);
        let rec = overs.try_recv().unwrap();
        assert_eq!((rec.mode.as_str(), rec.text.as_str()), ("RADE", "M9PSY"), "{rec:?}");
        crate::radetx::SLOW_US.store(0, Ordering::Relaxed);
    }

    /// RADE V2 through the transmitter, after a V1 over (the encoder changes with the version), the encoder as slow
    /// as above: a 33-character callsign refused, a compound one of 14 sent; keyed, the modem starts about 120 ms
    /// after the first microphone audio (its lead is shorter: a V2 frame is 40 ms of speech) and never pauses;
    /// released, the speech in hand, V2's end-of-over frame (960 at 8 kHz) and the chain's tail; logged as RADEV2
    /// with the callsign; its peaks near the chain's −1.5 dBFS.
    #[test]
    fn a_rade_v2_over_with_a_fake_radio() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        let status = || f.tx.status.lock().clone();
        let (otx, mut overs) = tokio::sync::mpsc::unbounded_channel();
        f.tx.overs.lock().push(otx);
        crate::radetx::SLOW_US.store(15_000, Ordering::Relaxed);
        let spec = |v: rade::Version, call: &str| TxSpec {
            rade: true,
            rade_version: v,
            call: call.into(),
            params: TxParams::data(dsp::tx::TxMode::DigU),
            ..TxSpec::default()
        };
        let voice = |i: usize| -> Vec<f32> {
            (0..960)
                .map(|k| 0.2 * ((i * 960 + k) as f32 * 0.04).sin() * ((i * 960 + k) as f32 * 0.0011).sin())
                .collect()
        };
        // (a V1 over first)
        f.tx.cmd.send(TxCmd::Spec(spec(rade::Version::V1, "M9PSY"))).unwrap();
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        for i in 0..20 {
            f.tx.cmd.send(TxCmd::Audio(voice(i))).unwrap();
            f.renew_for(Duration::from_millis(20));
        }
        f.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
        f.renew_for(Duration::from_millis(700));
        assert_eq!(overs.try_recv().unwrap().mode, "RADE");

        f.tx.cmd.send(TxCmd::Spec(spec(rade::Version::V2, &"A".repeat(33)))).unwrap();
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert!(
            !status().ptt && status().reason.as_deref().is_some_and(|r| r.contains("32 characters")),
            "{:?}",
            status().reason
        );

        f.tx.cmd.send(TxCmd::Spec(spec(rade::Version::V2, "m9psy/portable"))).unwrap();
        let before = f.dgrams.lock().len();
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        let t0 = Instant::now();
        let mut first = None;
        for i in 0..60 {
            f.tx.cmd.send(TxCmd::Audio(voice(i))).unwrap();
            f.tx.cmd.send(TxCmd::Renew).unwrap();
            let next = t0 + Duration::from_millis(20 * (i as u64 + 1));
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
            if first.is_none() && f.dgrams.lock().len() > before {
                first = Some(t0.elapsed());
            }
        }
        let first = first.unwrap();
        assert!(
            first >= Duration::from_millis(100) && first < Duration::from_millis(240),
            "first sent {first:?} after the first audio"
        );
        let at_release = f.dgrams.lock().len();
        f.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
        f.renew_for(Duration::from_millis(700));
        let g = f.dgrams.lock();
        let b = g.last().unwrap().burst;
        let over: Vec<&Dgram> = g.iter().filter(|d| d.burst == b).collect();
        assert!(over.windows(2).all(|w| w[1].index == w[0].index + 360), "contiguous");
        let last = over.last().unwrap();
        assert!(last.flags & proto::hlt1::LAST != 0 && last.flags & proto::hlt1::ABORT == 0);
        let lates = over.windows(2).filter(|w| w[1].at.duration_since(w[0].at) > Duration::from_millis(40)).count();
        assert_eq!(lates, 0, "the modem paused");
        let after: usize = g[at_release..].iter().map(|d| d.keys.len()).sum();
        let tail = TxChain::new(crate::radetx::chain_params(dsp::tx::TxMode::DigU)).delay();
        let least = 960 * 6 + RADE_TAIL + tail + dsp::tx::RAMP;
        assert!(after >= least, "{after} samples after release, under {least}");
        assert!(after <= least + 2 * 1_920 + 3 * 960, "{after} samples after release");
        let peak = over.iter().map(|d| d.peak).fold(0f32, f32::max) / 32_767.0;
        assert!(peak > 0.75, "peak {peak}");
        drop(g);
        assert!(!status().ptt);
        let rec = overs.try_recv().unwrap();
        assert_eq!((rec.mode.as_str(), rec.text.as_str()), ("RADEV2", "M9PSY/PORTABLE"), "{rec:?}");
        crate::radetx::SLOW_US.store(0, Ordering::Relaxed);
    }

    /// RADE's test signal (the two-tone, speech to the encoder) with the encoder as slow as a Raspberry Pi 4's: it
    /// keys with the microphone's lead, the first datagram not before the first frame is in hand, then never a
    /// pause, never more than a datagram's worth late; released, the end of the over. Again at once (as a second
    /// press), the same.
    #[test]
    fn a_rade_test_signal_over() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        crate::radetx::SLOW_US.store(15_000, Ordering::Relaxed);
        let test = TestSignal { f1: 1_000.0, f2: Some(1_190.0), level_db: -18.0, processed: false };
        f.tx.cmd
            .send(TxCmd::Spec(TxSpec {
                rade: true,
                call: "M9PSY".into(),
                test: Some(test),
                params: TxParams::data(dsp::tx::TxMode::DigL),
                ..TxSpec::default()
            }))
            .unwrap();
        // (the monitor listening: it hears the speech the encoder took, the tones, not the modem)
        let (mtx, mut mrx) = tokio::sync::mpsc::channel(1_000);
        f.tx.monitor.lock().push(mtx);
        for round in 0..2 {
            let before = f.dgrams.lock().len();
            let t0 = Instant::now();
            f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
            f.renew_for(Duration::from_millis(1_500));
            f.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
            f.renew_for(Duration::from_millis(800));
            let g = f.dgrams.lock();
            let over: Vec<&Dgram> = g[before..].iter().collect();
            assert!(!over.is_empty(), "round {round}: nothing sent: {:?}", f.tx.status.lock().reason);
            let first = over[0].at.duration_since(t0);
            assert!(first >= Duration::from_millis(150), "round {round}: first datagram {first:?} after the key");
            assert!(over.windows(2).all(|w| w[1].index == w[0].index + 360), "round {round}: contiguous");
            let lates = over.windows(2).filter(|w| w[1].at.duration_since(w[0].at) > Duration::from_millis(40)).count();
            assert_eq!(lates, 0, "round {round}: a pause");
            let last = over.last().unwrap();
            assert!(
                last.flags & proto::hlt1::LAST != 0 && last.flags & proto::hlt1::ABORT == 0,
                "round {round}: ended as asked"
            );
            drop(g);
            assert_eq!(f.tx.status.lock().reason.as_deref(), Some("PTT released"), "round {round}");
            assert_eq!(f.tx.status.lock().starved, 0, "round {round}: starved");
            let mut a = Vec::new();
            while let Ok(b) = mrx.try_recv() {
                a.extend(b);
            }
            assert!(a.len() >= 48_000, "round {round}: {} samples of monitor audio", a.len());
            let mid = &a[a.len() / 4..a.len() / 2];
            let at = |f: f32| {
                let (mut re, mut im) = (0f32, 0f32);
                for (i, v) in mid.iter().enumerate() {
                    let p = 2.0 * std::f32::consts::PI * f * i as f32 / 48_000.0;
                    re += v * p.cos();
                    im += v * p.sin();
                }
                re * re + im * im
            };
            // (the tone against where the modem is too, 1.6 and 2.2 kHz)
            let tone = at(1_000.0);
            for f in [1_600.0, 2_200.0] {
                assert!(tone > 1_000.0 * at(f), "round {round}: the monitor at 1 kHz {tone} against {f} Hz {}", at(f));
            }
        }
        f.tx.monitor.lock().clear();
        crate::radetx::SLOW_US.store(0, Ordering::Relaxed);
    }

    fn cw_spec() -> TxSpec {
        TxSpec { cw: true, cw_cfg: CwSpec { wpm: 20.0, hang_ms: 300, lead_ms: 60 }, ..TxSpec::default() }
    }

    #[test]
    fn each_window_on_a_radio_keys_with_its_own_settings() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        let first = || TxSpec { freq_hz: 7.0358e6, ..cw_spec() };
        let second = || TxSpec { freq_hz: 14.2e6, ..TxSpec::default() };
        let own = |by: u64, spec: TxSpec, keying: bool| f.tx.cmd.send(TxCmd::Own { by, spec, keying }).unwrap();
        let dit = |at: f64| {
            f.tx.cmd.send(TxCmd::CwKey { down: true, client_ms: at }).unwrap();
            f.tx.cmd.send(TxCmd::CwKey { down: false, client_ms: at + 60.0 }).unwrap();
        };
        // The first window's, in CW; then a second one's on the same radio, in USB on another band, which goes away.
        own(1, first(), false);
        own(2, second(), false);
        until(&f, "the second window's settings", |s| s.spec_by == 2 && s.freq_hz == 14.2e6);
        // (as it was: the first one's key did nothing at all; it says why now)
        dit(1_000.0);
        until(&f, "the reason", |s| s.reason.as_deref().unwrap_or("").contains("isn't in CW"));
        assert!(!f.tx.status.lock().ptt);
        // Its own settings go with its key: on the air at once, in CW, on its frequency.
        own(1, first(), true);
        dit(2_000.0);
        until(&f, "the first window's over", |s| s.ptt && s.spec_by == 1 && s.freq_hz == 7.0358e6);
        // The second one keying meanwhile changes nothing of what's on the air.
        own(2, second(), true);
        std::thread::sleep(Duration::from_millis(50));
        let s = f.tx.status.lock().clone();
        assert!(s.spec_by == 1 && s.freq_hz == 7.0358e6);
        f.renew_for(Duration::from_millis(700));
        until(&f, "the over's end", |s| !s.ptt);
        // Free: the second one's.
        own(2, second(), true);
        until(&f, "the second window's again", |s| s.spec_by == 2 && s.freq_hz == 14.2e6);
        // Another's bad frequency isn't this one's refusal.
        own(2, TxSpec { freq_hz: 6.0e6, ..TxSpec::default() }, false);
        until(&f, "refused for its frequency", |s| s.refused.is_some() && s.refused_by_spec && s.spec_by == 2);
    }

    #[test]
    fn a_cw_over_keyed_while_the_radio_ends_the_last_waits_for_it_and_keeps_its_timing() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        *f.linger.lock() = Duration::from_millis(150);
        f.tx.cmd.send(TxCmd::Spec(cw_spec())).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        // A dit, the break-in runs out (300 ms), and 20 ms after the burst's last datagram a 100 ms element.
        f.tx.cmd.send(TxCmd::CwKey { down: true, client_ms: 1_000.0 }).unwrap();
        f.tx.cmd.send(TxCmd::CwKey { down: false, client_ms: 1_060.0 }).unwrap();
        let t0 = Instant::now();
        let ended = loop {
            assert!(t0.elapsed() < Duration::from_secs(2), "the first over never ended");
            let _ = f.tx.cmd.send(TxCmd::Renew);
            if let Some(d) = f.dgrams.lock().iter().rev().find(|d| d.flags & proto::hlt1::LAST != 0) {
                break (d.at, d.burst);
            }
            std::thread::sleep(Duration::from_millis(2));
        };
        std::thread::sleep(Duration::from_millis(20));
        let now_ms = 1_060.0 + t0.elapsed().as_secs_f64() * 1e3;
        f.tx.cmd.send(TxCmd::CwKey { down: true, client_ms: now_ms }).unwrap();
        f.tx.cmd.send(TxCmd::CwKey { down: false, client_ms: now_ms + 100.0 }).unwrap();
        f.renew_for(Duration::from_millis(900));
        let g = f.dgrams.lock();
        let first = g.iter().find(|d| d.burst != ended.1 && d.at > ended.0).expect("a second burst");
        let waited = first.at.duration_since(ended.0);
        assert!(waited >= Duration::from_millis(145), "the second burst waited for the radio: {waited:?}");
        assert!(waited < Duration::from_millis(300), "and no longer: {waited:?}");
        drop(g);
        let runs = f.key_runs();
        let downs: Vec<usize> = runs.iter().filter(|r| r.0).map(|r| r.1).collect();
        assert_eq!(downs, vec![4_800], "the element keeps its length: {runs:?}");
        let r = f.tx.status.lock().reason.clone().unwrap_or_default();
        assert!(!r.contains("underrun") && !r.contains("overflow"), "{r}");
    }

    #[test]
    fn a_voice_over_keyed_while_the_radio_ends_the_last_waits_for_it() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        *f.linger.lock() = Duration::from_millis(150);
        // (the microphone: a block every 20 ms, as a page sends it)
        let mic = f.tx.cmd.clone();
        let feeder = std::thread::spawn(move || {
            let t = Instant::now();
            let mut n = 0u32;
            while t.elapsed() < Duration::from_millis(1_500) {
                let _ = mic.send(TxCmd::Audio(vec![0.05; BLOCK]));
                n += 1;
                let next = Duration::from_millis(20 * n as u64);
                if let Some(w) = next.checked_sub(t.elapsed()) {
                    std::thread::sleep(w);
                }
            }
        });
        // (VOX keying again just after an over: PTT off, then on 20 ms after the burst's last datagram)
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        f.renew_for(Duration::from_millis(300));
        f.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
        let t0 = Instant::now();
        let ended = loop {
            assert!(t0.elapsed() < Duration::from_secs(2), "the first over never ended");
            if let Some(d) = f.dgrams.lock().iter().rev().find(|d| d.flags & proto::hlt1::LAST != 0) {
                break (d.at, d.burst);
            }
            std::thread::sleep(Duration::from_millis(2));
        };
        std::thread::sleep(Duration::from_millis(20));
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        f.renew_for(Duration::from_millis(500));
        f.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
        f.renew_for(Duration::from_millis(200));
        feeder.join().unwrap();
        let g = f.dgrams.lock();
        let first = g.iter().find(|d| d.burst != ended.1 && d.at > ended.0).expect("a second burst");
        let waited = first.at.duration_since(ended.0);
        assert!(waited >= Duration::from_millis(145), "the second burst waited for the radio: {waited:?}");
        assert!(waited < Duration::from_millis(300), "and no longer: {waited:?}");
        // (sent at the real-time rate from its start: the radio's FIFO never overfilled)
        let b: Vec<&Dgram> = g.iter().filter(|d| d.burst == first.burst).collect();
        let span = b.last().unwrap().at.duration_since(b[0].at).as_secs_f64();
        let samples = (b.len() - 1) as f64 * 360.0;
        assert!(samples / 48_000.0 < span + 0.040, "{samples} samples in {span:.3} s");
        drop(g);
        let r = f.tx.status.lock().reason.clone().unwrap_or_default();
        assert!(!r.contains("underrun") && !r.contains("overflow"), "{r}");
    }

    /// The most a real radio's TX FIFO would hold of a burst (samples), as the gateware fills it: it keys
    /// `rf_delay` after the first datagram arrives (the pre-fill, 20 ms, is less), then reads 48,000 a second;
    /// each datagram's samples are in it from its arrival. (Its ring takes 2,040: a datagram past that is dropped.)
    fn fifo_peak(b: &[&Dgram]) -> f64 {
        let key = b[0].at + Duration::from_millis(RF_DELAY_MS as u64);
        b.iter()
            .map(|d| {
                let read = d.at.saturating_duration_since(key).as_secs_f64() * 48_000.0;
                (d.index as usize + d.iq.len().max(d.keys.len())) as f64 - read
            })
            .fold(0.0, f64::max)
    }

    /// A voice over whose first datagram is held up in the transmit loop by `due` (as it falls due) or `send` (after
    /// the clock is read, before it goes): the bursts' datagrams, as the fake radio got them.
    fn voice_over_held_up(due: Duration, send: Duration) -> Vec<Dgram> {
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        let mic = f.tx.cmd.clone();
        let feeder = std::thread::spawn(move || {
            let t = Instant::now();
            let mut n = 0u32;
            while t.elapsed() < Duration::from_millis(800) {
                let _ = mic.send(TxCmd::Audio(vec![0.05; BLOCK]));
                n += 1;
                if let Some(w) = Duration::from_millis(20 * n as u64).checked_sub(t.elapsed()) {
                    std::thread::sleep(w);
                }
            }
        });
        STALL_DUE_US.store(due.as_micros() as u64, Ordering::SeqCst);
        STALL_SEND_US.store(send.as_micros() as u64, Ordering::SeqCst);
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        f.renew_for(Duration::from_millis(500));
        f.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
        f.renew_for(Duration::from_millis(200));
        feeder.join().unwrap();
        // (both taken: the over's first datagram met them)
        assert_eq!(STALL_DUE_US.load(Ordering::SeqCst) + STALL_SEND_US.load(Ordering::SeqCst), 0);
        let r = f.tx.status.lock().reason.clone().unwrap_or_default();
        assert!(!r.contains("underrun") && !r.contains("overflow"), "{r}");
        std::mem::take(&mut *f.dgrams.lock())
    }

    #[test]
    fn a_first_datagram_held_up_leaves_the_radio_room_when_it_keys() {
        let _ports = FAKE_PORTS.lock();
        // (none: what the radio holds when it keys is `rf_delay`'s worth, the target, 600 short of its 2,040)
        // (held up 5 to 20 ms as the first datagram fell due, or between the clock and the send: the rest of what
        // was due came at once on top, and the radio, sequencing from the first's arrival, overflowed: rpi4)
        for (due, send) in [(0, 0), (10, 0), (18, 0), (0, 10), (0, 18), (12, 12)] {
            let g = voice_over_held_up(Duration::from_millis(due), Duration::from_millis(send));
            let burst = g.iter().find(|d| d.format == 0 && d.flags & proto::hlt1::ABORT == 0).expect("a burst").burst;
            let b: Vec<&Dgram> = g.iter().filter(|d| d.burst == burst && d.flags & proto::hlt1::ABORT == 0).collect();
            assert!(b.len() > 40, "{} datagrams", b.len());
            let peak = fifo_peak(&b);
            // (a datagram's worth of the test computer's own jitter allowed)
            assert!(peak <= FIFO_TARGET + 360.0 + 1.0, "held up {due} + {send} ms: the radio's FIFO up to {peak:.0}");
            assert!(peak < 2_040.0 - 239.0, "held up {due} + {send} ms: {peak:.0}, too little room");
        }
    }

    /// What the ring-model radio saw of the last burst.
    #[derive(Default)]
    struct RingLog {
        /// Each datagram it kept, by sample index (kept twice at one index: a bug), and each index's samples as
        /// they first came.
        kept: std::collections::BTreeMap<u32, Vec<u32>>,
        first: std::collections::BTreeMap<u32, Vec<u32>>,
        overflows: u32,
        gaps: u32,
        late: u32,
        /// Times its FIFO ran dry before the burst's end, and whether that unkeyed it (200 ms dry).
        underruns: u32,
        unkeyed: bool,
        clears: u32,
    }

    struct RingRadio {
        tx: Tx,
        log: Arc<Mutex<RingLog>>,
    }

    impl RingRadio {
        fn renew_for(&self, d: Duration) {
            let end = Instant::now() + d;
            while Instant::now() < end {
                let _ = self.tx.cmd.send(TxCmd::Renew);
                std::thread::sleep(Duration::from_millis(100));
            }
        }

        /// The burst as it would play: every kept datagram in order from index 0, none missing, each as first sent.
        fn assert_whole(&self) {
            let g = self.log.lock();
            assert!(g.kept.len() > 20, "{} datagrams kept", g.kept.len());
            let mut next = 0u32;
            for (i, v) in &g.kept {
                assert_eq!(*i, next, "kept datagrams not contiguous at {i} (expected {next})");
                assert_eq!(Some(v), g.first.get(i), "datagram {i} sent again with other samples");
                next = i + v.len() as u32;
            }
        }
    }

    /// A radio that keeps a burst's samples as the gateware's TX ring does (`ko_txin.v`, `ko_tx.v`): 2,040 samples;
    /// keyed `rf_delay` (30 ms) + `late_key` after the burst's first datagram, then read at 48 kHz (held still for
    /// each of `holds` (from key-on, how long) as well); a datagram whose end would be more than 2,040 ahead of the reader
    /// is dropped, overflow, its next expected index left where it was; one ahead of that index leaves a zero gap,
    /// one behind is dropped as late; dry before the burst's last datagram: underrun, unkeyed after 200 ms. Faults
    /// latch until a 0x34 write with bit 1 (or the next burst). HLS1 after each datagram, each fault change, and
    /// every 100 ms.
    fn ring_radio(data: UdpSocket, cmd: UdpSocket, late_key: Duration, holds: &[(Duration, Duration)]) -> RingRadio {
        let holds = holds.to_vec();
        let stream = hl2::io::Stream::new(Ipv4Addr::LOCALHOST).unwrap();
        let (wtx, _wrx) = crossbeam_channel::unbounded();
        let (htx, hrx) = crossbeam_channel::unbounded();
        let gate: Arc<crate::KeyGate> = Default::default();
        let (tx, _t) = start(
            stream.sender().unwrap(),
            wtx,
            gate.clone(),
            hrx,
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
            0.0,
            Default::default(),
            Default::default(),
            Default::default(),
            "test".into(),
            true,
        )
        .unwrap();
        let g2 = gate.clone();
        std::thread::spawn(move || {
            let mut seen = u32::MAX;
            loop {
                let e = g2.epoch.load(Ordering::SeqCst);
                if e != seen {
                    seen = e;
                    std::thread::sleep(Duration::from_millis(5));
                    g2.acked.store(e.wrapping_add(1), Ordering::SeqCst);
                }
                std::thread::sleep(Duration::from_millis(1));
                if Arc::strong_count(&g2) == 1 {
                    return;
                }
            }
        });
        let log: Arc<Mutex<RingLog>> = Default::default();
        let lg = log.clone();
        data.set_read_timeout(Some(Duration::from_millis(1))).unwrap();
        cmd.set_nonblocking(true).unwrap();
        std::thread::spawn(move || {
            let mut buf = [0u8; 2048];
            let (mut cur, mut open, mut stopped) = (None::<u16>, false, false);
            let (mut expi, mut hw, mut rpos) = (0u32, 0u32, 0f64);
            let (mut key_at, mut last_t, mut dry) = (None::<Instant>, Instant::now(), None::<Instant>);
            let (mut faults, mut seq_last, mut zf, mut late) = (0u16, 0u32, 0u16, 0u16);
            let mut last_end = None::<u32>;
            let mut next = Instant::now();
            loop {
                let now = Instant::now();
                // the reader
                if let Some(k) = key_at.filter(|_| !stopped) {
                    let from = last_t.max(k);
                    if now > from {
                        let mut dt = (now - from).as_secs_f64();
                        for &(h0, hd) in &holds {
                            let (a, b) = (k + h0, k + h0 + hd);
                            let (lo, hi) = (from.max(a), now.min(b));
                            if hi > lo {
                                dt -= (hi - lo).as_secs_f64();
                            }
                        }
                        rpos += dt * 48_000.0;
                        if rpos >= hw as f64 {
                            rpos = hw as f64;
                            if last_end == Some(hw) {
                                key_at = None;
                                open = false;
                            } else if dry.is_none() {
                                dry = Some(now);
                                faults |= UNDERRUN;
                                lg.lock().underruns += 1;
                            } else if dry.is_some_and(|d| now - d >= Duration::from_millis(200)) {
                                stopped = true;
                                key_at = None;
                                lg.lock().unkeyed = true;
                            }
                        } else {
                            dry = None;
                        }
                    }
                }
                last_t = now;
                let before = faults;
                let mut report = false;
                // a fault clear
                while let Ok(n) = cmd.recv(&mut buf) {
                    if n >= 9 && buf[..4] == [0xef, 0xfe, 0x05, 0x7f] && buf[4] >> 1 == 0x34 {
                        let v = u32::from_be_bytes(buf[5..9].try_into().unwrap());
                        if v & 2 != 0 {
                            faults = 0;
                            lg.lock().clears += 1;
                        }
                    }
                }
                if let Ok(n) = data.recv(&mut buf) {
                    let d = &buf[..n];
                    if n >= 24 && &d[..4] == b"HLT1" {
                        report = true;
                        seq_last = u32::from_le_bytes(d[4..8].try_into().unwrap());
                        let idx = u32::from_le_bytes(d[8..12].try_into().unwrap());
                        let (flags, ns) = (d[18], u16::from_le_bytes([d[20], d[21]]) as u32);
                        let burst = u16::from_le_bytes([d[22], d[23]]);
                        let smp: Vec<u32> = (0..ns as usize)
                            .map(|k| u32::from_le_bytes(d[24 + 4 * k..28 + 4 * k].try_into().unwrap()))
                            .collect();
                        let mut g = lg.lock();
                        if flags & proto::hlt1::ABORT != 0 || flags & proto::hlt1::KEY == 0 {
                            if Some(burst) == cur {
                                open = false;
                                key_at = None;
                            }
                        } else if idx == 0 && Some(burst) != cur {
                            cur = Some(burst);
                            (open, stopped, dry, faults, last_end) = (true, false, None, 0, None);
                            (expi, hw, rpos) = (ns, ns, 0.0);
                            key_at = Some(now + Duration::from_millis(RF_DELAY_MS as u64) + late_key);
                            *g = RingLog::default();
                            g.kept.insert(0, smp.clone());
                            g.first.insert(0, smp);
                            if flags & proto::hlt1::LAST != 0 {
                                last_end = Some(ns);
                            }
                        } else if Some(burst) == cur && open && !stopped && idx >= expi {
                            g.first.entry(idx).or_insert_with(|| smp.clone());
                            if idx > expi {
                                faults |= 1 << 2;
                                zf = zf.wrapping_add((idx - expi) as u16);
                                g.gaps += 1;
                            }
                            if idx as f64 - rpos.floor() > (2_040 - ns) as f64 {
                                faults |= OVERFLOW;
                                g.overflows += 1;
                            } else {
                                assert!(!g.kept.contains_key(&idx), "kept twice at {idx}");
                                g.kept.insert(idx, smp);
                                expi = idx + ns;
                                hw = hw.max(idx + ns);
                                if flags & proto::hlt1::LAST != 0 {
                                    last_end = Some(idx + ns);
                                }
                            }
                        } else {
                            if Some(burst) == cur {
                                g.first.entry(idx).or_insert(smp);
                            }
                            late = late.wrapping_add(1);
                            faults |= 1 << 3;
                            g.late += 1;
                        }
                    }
                }
                if report || faults != before || now >= next {
                    next = now + Duration::from_millis(100);
                    let state = match key_at {
                        Some(k) if now < k => TxState::Sequencing,
                        Some(_) => TxState::Keyed,
                        None => TxState::Idle,
                    };
                    let h = Hls1 {
                        seq: seq_last,
                        burst: cur.unwrap_or(0),
                        fifo: (hw as f64 - rpos.floor()) as u16,
                        state,
                        atu: 0,
                        faults,
                        tick_now: 0,
                        key_on_tick: 0,
                        key_off_tick: 0,
                        fwd: 0,
                        rev: 2,
                        temp: 1_005,
                        current: 0,
                        zero_filled: zf,
                        late,
                        inputs: 0,
                    };
                    if htx.send(h).is_err() {
                        return;
                    }
                }
            }
        });
        RingRadio { tx, log }
    }

    /// A voice over of `secs` into the ring-model radio: its microphone a block every 20 ms.
    fn ring_voice_over(r: &RingRadio, secs: f64) {
        let mic = r.tx.cmd.clone();
        let feeder = std::thread::spawn(move || {
            let t = Instant::now();
            let mut n = 0u32;
            while t.elapsed() < Duration::from_secs_f64(secs + 0.3) {
                let v: Vec<f32> = (0..BLOCK).map(|i| 0.3 * ((n as usize * BLOCK + i) as f32 * 0.13).sin()).collect();
                let _ = mic.send(TxCmd::Audio(v));
                n += 1;
                if let Some(w) = Duration::from_millis(20 * n as u64).checked_sub(t.elapsed()) {
                    std::thread::sleep(w);
                }
            }
        });
        r.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        r.renew_for(Duration::from_secs_f64(secs));
        r.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
        r.renew_for(Duration::from_millis(400));
        feeder.join().unwrap();
    }

    #[test]
    fn the_ring_model_radio_keeps_a_whole_voice_over_sent_on_time() {
        let _ports = FAKE_PORTS.lock();
        let (data, cmd) = fake_ports();
        let r = ring_radio(data, cmd, Duration::ZERO, &[]);
        ring_voice_over(&r, 0.8);
        assert_eq!(r.tx.status.lock().reason.as_deref(), Some("PTT released"));
        let g = r.log.lock();
        assert_eq!((g.overflows, g.underruns, g.gaps, g.late, g.unkeyed), (0, 0, 0, 0, false));
        drop(g);
        r.assert_whole();
    }

    #[test]
    fn a_radio_keying_late_overflows_and_the_over_goes_on_whole() {
        let _ports = FAKE_PORTS.lock();
        let (data, cmd) = fake_ports();
        // (keyed 15 ms later than `rf_delay`: what came meanwhile is 720 samples more than its FIFO's room)
        let r = ring_radio(data, cmd, Duration::from_millis(15), &[]);
        ring_voice_over(&r, 0.8);
        assert_eq!(r.tx.status.lock().reason.as_deref(), Some("PTT released"));
        let g = r.log.lock();
        assert!(g.overflows >= 1 && g.clears >= 1, "overflows {} clears {}", g.overflows, g.clears);
        assert_eq!((g.underruns, g.unkeyed), (0, false), "the FIFO ran dry");
        drop(g);
        r.assert_whole();
    }

    #[test]
    fn a_reader_held_up_mid_over_overflows_and_the_over_goes_on_whole() {
        let _ports = FAKE_PORTS.lock();
        let (data, cmd) = fake_ports();
        // (its reading held 25 ms, 250 ms in, and again 600 ms in: the timeline runs 1,200 samples ahead each time;
        // the faults cleared at the first let the second be seen)
        let hold = Duration::from_millis(25);
        let r = ring_radio(
            data,
            cmd,
            Duration::ZERO,
            &[(Duration::from_millis(250), hold), (Duration::from_millis(600), hold)],
        );
        ring_voice_over(&r, 1.0);
        assert_eq!(r.tx.status.lock().reason.as_deref(), Some("PTT released"));
        let g = r.log.lock();
        assert!(g.overflows >= 2 && g.clears >= 2, "overflows {} clears {}", g.overflows, g.clears);
        assert_eq!((g.underruns, g.unkeyed), (0, false), "the FIFO ran dry");
        drop(g);
        r.assert_whole();
    }

    #[test]
    fn an_over_overflowing_past_its_recoveries_ends_saying_why() {
        let _ports = FAKE_PORTS.lock();
        let (data, cmd) = fake_ports();
        // (its reading held 25 ms every 100 ms: one more overflow than an over recovers from)
        let holds: Vec<(Duration, Duration)> = (0..RECOVERIES as u64 + 3)
            .map(|k| (Duration::from_millis(150 + 100 * k), Duration::from_millis(25)))
            .collect();
        let r = ring_radio(data, cmd, Duration::ZERO, &holds);
        ring_voice_over(&r, 1.8);
        assert_eq!(
            r.tx.status.lock().reason.as_deref(),
            Some("radio: overflow, then underrun (its buffer overfilled: the samples came too early)")
        );
        let g = r.log.lock();
        assert_eq!(g.clears, RECOVERIES, "{} fault clears", g.clears);
        assert!(g.unkeyed);
    }

    #[test]
    fn a_data_transmission_into_a_radio_keying_late_goes_out_whole() {
        let _ports = FAKE_PORTS.lock();
        let (data, cmd) = fake_ports();
        let r = ring_radio(data, cmd, Duration::from_millis(15), &[]);
        let (etx, mut ev) = tokio::sync::mpsc::unbounded_channel();
        r.tx.data_events.lock().push(etx);
        r.tx.cmd.send(TxCmd::Data(data_req(1, tone(0.8), Instant::now() + Duration::from_millis(300)))).unwrap();
        let e = wait_for(&mut ev, 1, DataState::Done, 3.0);
        assert!(e.iter().all(|e| e.state != DataState::Failed), "{:?}", e.last());
        let g = r.log.lock();
        assert!(g.overflows >= 1, "no overflow to recover from");
        assert_eq!((g.underruns, g.unkeyed), (0, false), "the FIFO ran dry");
        drop(g);
        r.assert_whole();
    }

    #[test]
    fn a_cw_over_into_a_radio_keying_late_keeps_its_elements() {
        let _ports = FAKE_PORTS.lock();
        let (data, cmd) = fake_ports();
        let r = ring_radio(data, cmd, Duration::from_millis(15), &[]);
        r.tx.cmd.send(TxCmd::Spec(cw_spec())).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        r.tx.cmd.send(TxCmd::CwKey { down: true, client_ms: 1_000.0 }).unwrap();
        r.tx.cmd.send(TxCmd::CwKey { down: false, client_ms: 1_100.0 }).unwrap();
        r.tx.cmd.send(TxCmd::CwKey { down: true, client_ms: 1_200.0 }).unwrap();
        r.tx.cmd.send(TxCmd::CwKey { down: false, client_ms: 1_260.0 }).unwrap();
        r.renew_for(Duration::from_millis(900));
        let g = r.log.lock();
        assert!(g.overflows >= 1, "no overflow to recover from");
        assert_eq!((g.underruns, g.unkeyed), (0, false), "the FIFO ran dry");
        // (the elements as keyed: 100 ms and 60 ms, 100 ms apart)
        let keys: Vec<bool> = g.kept.values().flatten().map(|k| k & 1 == 1).collect();
        let mut runs: Vec<(bool, usize)> = Vec::new();
        for k in keys {
            match runs.last_mut() {
                Some((v, n)) if *v == k => *n += 1,
                _ => runs.push((k, 1)),
            }
        }
        let downs: Vec<usize> = runs.iter().filter(|r| r.0).map(|r| r.1).collect();
        assert_eq!(downs, vec![4_800, 2_880], "{runs:?}");
        drop(g);
        r.assert_whole();
    }

    #[test]
    fn transmitter_with_a_fake_radio() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        let status = || f.tx.status.lock().clone();

        // Tune on and straight off again: the queued "on" is stale (the ctl thread drops it), the "off" went direct.
        while f.writes.try_recv().is_ok() {}
        f.tx.cmd.send(TxCmd::Tune(true)).unwrap();
        f.tx.cmd.send(TxCmd::Tune(false)).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        let ons: Vec<u32> = f.writes.try_iter().filter(|w| w.0 == crate::KEY_ON).map(|w| w.1).collect();
        assert_eq!(ons.len(), 1, "one gated on");
        assert_ne!(ons[0], f.gate.epoch.load(Ordering::SeqCst), "the on is stale after the unkey");
        std::thread::sleep(Duration::from_millis(250));

        // CW text: "E E" at 20 wpm: dit, 7 dits up, dit, then the break-in delay and the burst's end.
        f.tx.cmd.send(TxCmd::Spec(cw_spec())).unwrap();
        f.tx.cmd.send(TxCmd::CwText("E E".into(), 0.0)).unwrap();
        f.renew_for(Duration::from_millis(1_400));
        let runs = f.key_runs();
        let downs: Vec<usize> = runs.iter().filter(|r| r.0).map(|r| r.1).collect();
        assert_eq!(downs, vec![2_880, 2_880], "{runs:?}");
        let gap = runs.iter().skip_while(|r| !r.0).nth(1).unwrap();
        assert_eq!(gap, &(false, 7 * 2_880));
        {
            let g = f.dgrams.lock();
            let last = g.last().unwrap();
            assert!(last.flags & proto::hlt1::LAST != 0, "the burst ends after the break-in delay");
            assert!(g.windows(2).all(|w| w[0].burst != w[1].burst || w[1].index == w[0].index + 360));
        }
        assert!(!status().ptt);

        // Text at its own speed (the set speed is 20 wpm): "E" at 40 wpm is a dit of 1,440 samples.
        f.tx.cmd.send(TxCmd::CwText("E".into(), 40.0)).unwrap();
        f.renew_for(Duration::from_millis(1_000));
        let downs: Vec<usize> = f.key_runs().iter().filter(|r| r.0).map(|r| r.1).collect();
        assert_eq!(downs, vec![1_440]);

        // A straight key: edges 100 ms apart on the client's clock are 4,800 samples apart on air, whatever the
        // network did to them on the way (the lead absorbs it).
        f.tx.cmd.send(TxCmd::CwKey { down: true, client_ms: 5_000.0 }).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        f.tx.cmd.send(TxCmd::CwKey { down: false, client_ms: 5_100.0 }).unwrap();
        f.tx.cmd.send(TxCmd::CwKey { down: true, client_ms: 5_150.0 }).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        f.tx.cmd.send(TxCmd::CwKey { down: false, client_ms: 5_175.0 }).unwrap();
        f.renew_for(Duration::from_millis(900));
        let runs = f.key_runs();
        let downs: Vec<usize> = runs.iter().filter(|r| r.0).map(|r| r.1).collect();
        assert_eq!(downs, vec![4_800, 1_200], "{runs:?}");

        // The lease: PTT with no renewals is cut within ~0.6 s, with an abort to the radio.
        f.tx.cmd.send(TxCmd::Spec(TxSpec::default())).unwrap();
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        let t0 = Instant::now();
        while status().ptt || t0.elapsed() < Duration::from_millis(50) {
            assert!(t0.elapsed() < Duration::from_secs(2), "not cut");
            std::thread::sleep(Duration::from_millis(10));
        }
        let cut_after = t0.elapsed();
        assert!(cut_after >= LEASE && cut_after < LEASE + Duration::from_millis(300), "{cut_after:?}");
        assert!(status().reason.unwrap().contains("connection lost"));
        assert!(f.dgrams.lock().last().unwrap().flags & proto::hlt1::ABORT != 0);

        // Status from the radio stops while keyed: cut, even though the client keeps renewing.
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        f.renew_for(Duration::from_millis(300));
        f.answering.store(false, Ordering::Relaxed);
        f.renew_for(Duration::from_millis(900));
        assert!(!status().ptt);
        assert!(status().reason.unwrap().contains("no status"), "{:?}", status().reason);
        // (its last word, keyed, not left standing: an amplifier's band following waits on it)
        f.renew_for(Duration::from_millis(200));
        assert!(!status().keyed, "{:?}", status().state);
        f.answering.store(true, Ordering::Relaxed);

        // A voice over released normally ends with the last flag, not an abort.
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        for _ in 0..10 {
            f.tx.cmd.send(TxCmd::Audio(vec![0.1; 960])).unwrap();
            f.tx.cmd.send(TxCmd::Renew).unwrap();
            std::thread::sleep(Duration::from_millis(20));
        }
        let at_release = f.dgrams.lock().len();
        f.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
        f.renew_for(Duration::from_millis(500));
        {
            let g = f.dgrams.lock();
            let last = g.last().unwrap();
            assert!(last.flags & proto::hlt1::LAST != 0 && last.flags & proto::hlt1::ABORT == 0);
            assert_eq!(last.format, proto::hlt1::FORMAT_IQ);
            // After the release: the audio still queued and the chain's tail (none of it cut), then the 5 ms fade,
            // and no more (the flush's block padding isn't sent).
            let after: usize = g[at_release..].iter().map(|d| d.keys.len()).sum();
            let tail = TxChain::new(TxParams::full(dsp::tx::TxMode::Usb)).delay();
            assert!(after >= tail + dsp::tx::RAMP, "{after} samples after release: the tail ({tail}) was cut");
            assert!(after <= tail + dsp::tx::RAMP + 2 * 1_920 + 960, "{after} samples after release");
            eprintln!("after release: {after} samples ({:.0} ms)", after as f64 / 48.0);
        }

        // Rehearsing a 1 kHz test tone: the monitor hears it (demodulated, at 1 kHz) and nothing goes to the radio.
        let sent = f.dgrams.lock().len();
        let (mtx, mut mrx) = tokio::sync::mpsc::channel(100);
        f.tx.monitor.lock().push(mtx);
        let test = TestSignal { f1: 1_000.0, f2: None, level_db: -6.0, processed: false };
        f.tx.cmd.send(TxCmd::Spec(TxSpec { test: Some(test), ..TxSpec::default() })).unwrap();
        f.tx.cmd.send(TxCmd::Rehearse(true)).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        // (its audio spectrum in the status: the tone's point the strongest)
        let v = status().audio_spectrum;
        assert_eq!(v.len(), crate::audiospec::POINTS);
        let top = (0..v.len()).max_by(|&i, &j| v[i].total_cmp(&v[j])).unwrap();
        assert!(crate::audiospec::edge(top) <= 1_000.0 && crate::audiospec::edge(top + 1) > 1_000.0, "{top}: {v:?}");
        // (and what goes in: the tone, before the processing; nothing as sent, nothing is)
        let vi = status().audio_in_spectrum;
        assert_eq!(vi.len(), crate::audiospec::POINTS);
        let top = (0..vi.len()).max_by(|&i, &j| vi[i].total_cmp(&vi[j])).unwrap();
        assert!(crate::audiospec::edge(top) <= 1_000.0 && crate::audiospec::edge(top + 1) > 1_000.0, "{top}: {vi:?}");
        assert!(status().audio_sent_spectrum.is_empty());
        f.tx.cmd.send(TxCmd::Rehearse(false)).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        let mut a = Vec::new();
        while let Ok(b) = mrx.try_recv() {
            a.extend(b);
        }
        assert!(a.len() >= 9_600, "{} samples of monitor audio", a.len());
        assert_eq!(f.dgrams.lock().len(), sent, "rehearsing sent something to the radio");
        assert!(status().rehearse == false && !status().keyed);
        // The last 4,800 samples (past the chain's start-up): the power at 1 kHz against 1.5 kHz.
        let tail = &a[a.len() - 4_800..];
        let at = |f: f32| {
            let (mut re, mut im) = (0f32, 0f32);
            for (i, v) in tail.iter().enumerate() {
                let p = 2.0 * std::f32::consts::PI * f * i as f32 / 48_000.0;
                re += v * p.cos();
                im += v * p.sin();
            }
            (re * re + im * im).sqrt() / tail.len() as f32
        };
        assert!(at(1_000.0) > 0.05 && at(1_000.0) > 100.0 * at(1_500.0), "{} {}", at(1_000.0), at(1_500.0));
        f.tx.monitor.lock().clear();
        // (and none once the audio stops)
        std::thread::sleep(Duration::from_millis(400));
        assert!(status().audio_spectrum.is_empty() && status().audio_in_spectrum.is_empty());

        // The PTT output: off is 0x34 [6], written at once (idle) and with the next key.
        while f.writes.try_recv().is_ok() {}
        f.tx.cmd.send(TxCmd::Spec(TxSpec { ptt_out: false, ..TxSpec::default() })).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        let w: Vec<Write> = f.w34();
        assert!(!w.is_empty() && w.iter().all(|w| w.1 & 1 << 6 != 0), "{w:x?}");
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        f.renew_for(Duration::from_millis(200));
        f.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
        f.renew_for(Duration::from_millis(300));
        let w: Vec<Write> = f.w34();
        assert!(w.iter().any(|w| w.1 & 1 != 0 && w.1 & 1 << 6 != 0), "keyed with the PTT output off: {w:x?}");

        // Loopback: set with the key-down, and cleared again once the radio is idle (the receivers back on the ADC).
        while f.writes.try_recv().is_ok() {}
        f.tx.cmd.send(TxCmd::Spec(TxSpec { loopback: true, ..TxSpec::default() })).unwrap();
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        f.renew_for(Duration::from_millis(200));
        let w: Vec<Write> = f.w34();
        assert!(w.iter().any(|w| w.1 & 1 << 3 != 0), "loopback set at key-down: {w:x?}");
        f.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
        f.renew_for(Duration::from_millis(400));
        let w: Vec<Write> = f.w34();
        assert!(w.last().is_some_and(|w| w.1 & 1 << 3 == 0), "loopback cleared after the over: {w:x?}");
    }

    /// A tone of `secs` at 48 kHz, peak 1.
    fn tone(secs: f64) -> Arc<Vec<f32>> {
        Arc::new(
            (0..(secs * 48_000.0) as usize)
                .map(|i| (i as f32 * 1_500.0 / 48_000.0 * std::f32::consts::TAU).sin())
                .collect(),
        )
    }

    fn data_req(id: u32, audio: Arc<Vec<f32>>, at: Instant) -> DataReq {
        DataReq {
            id,
            audio,
            at,
            freq_hz: 14.074e6,
            emission: Emission::Usb,
            low_hz: 100.0,
            high_hz: 3_000.0,
            level_db: -6.0,
            label: "test".into(),
            mode: "TEST".into(),
            text: String::new(),
            stream: None,
            envelope: Envelope::Constant,
            drive: None,
        }
    }

    /// Sent on another band than the transmitter's: with the drive given for it, whatever happens to the transmitter's
    /// meanwhile. Without one: the transmitter's, as it's moved.
    #[test]
    fn a_data_transmission_with_a_drive_of_its_own() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        let mut ev = events(&f);
        let (otx, mut overs) = tokio::sync::mpsc::unbounded_channel();
        f.tx.overs.lock().push(otx);
        let set = |(drive4, drive_db)| TxSpec { freq_hz: 7.1e6, drive4, drive_db, ..TxSpec::default() };
        f.tx.cmd.send(TxCmd::Spec(set((5, -9.0)))).unwrap();
        // (the drive given, where the transmitter's is moved to while it's on the air, and the most it went out with)
        for (id, drive, to, most) in [
            (1, Some((3, -12.0)), (8, -6.0), (3, -12.0)),
            (2, None, (9, -5.0), (9, -5.0)),
            (3, Some((11, -2.0)), (9, -5.0), (11, -2.0)),
        ] {
            let at = Instant::now() + DATA_LEAD + Duration::from_millis(50);
            f.tx.cmd.send(TxCmd::Data(DataReq { drive, ..data_req(id, tone(1.0), at) })).unwrap();
            wait_for(&mut ev, id, DataState::OnAir, 1.5);
            f.tx.cmd.send(TxCmd::Spec(set(to))).unwrap();
            wait_for(&mut ev, id, DataState::Done, 3.0);
            std::thread::sleep(Duration::from_millis(200));
            let o = overs.try_recv().expect("logged");
            assert_eq!((o.freq_hz, o.drive4, o.drive_db), (14.074e6, most.0, most.1), "{id}");
        }
    }

    /// The data transmissions' events, as the session that asked would get them.
    fn events(f: &Fake) -> tokio::sync::mpsc::UnboundedReceiver<DataStatus> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        f.tx.data_events.lock().push(tx);
        rx
    }

    /// Wait for the transmission `id` to reach `state` (within `secs`), every event on the way.
    fn wait_for(
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<DataStatus>,
        id: u32,
        state: DataState,
        secs: f64,
    ) -> Vec<DataStatus> {
        let end = Instant::now() + Duration::from_secs_f64(secs);
        let mut seen = Vec::new();
        while Instant::now() < end {
            match rx.try_recv() {
                Ok(e) => {
                    let done = e.id == id && e.state == state;
                    seen.push(e);
                    if done {
                        return seen;
                    }
                }
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        panic!("{id} never got to {state:?}: {seen:?}");
    }

    /// The sample (of the last burst) where the signal starts: when it was sent.
    fn first_loud(f: &Fake) -> Option<Instant> {
        let g = f.dgrams.lock();
        let b = g.last()?.burst;
        g.iter()
            .filter(|d| d.burst == b)
            .find_map(|d| d.loud.iter().position(|&l| l).map(|k| d.at + Duration::from_secs_f64(k as f64 / 48_000.0)))
    }

    /// A stall is told of, but not a data transmission's preparation; each over has its own count.
    #[test]
    fn stalls_are_counted_an_over_at_a_time() {
        let ms = Duration::from_millis;
        let mut t = Instant::now();
        let mut s = Stalls::new(t);
        // A turn that works `work` ms, `wait` ms after the last: whether what came before it was logged.
        let mut turn = |wait: u64, work: u64, idle: bool, prepared: bool| {
            t += ms(wait);
            let said = s.begin(t, idle);
            s.end(t, t + ms(work), prepared);
            t += ms(work);
            said
        };
        assert_eq!(turn(50, 15, true, true), None, "idle");
        assert_eq!(turn(1, 0, false, false), None, "its preparation");
        assert_eq!(turn(13, 0, false, false), Some((ms(13), ms(13))), "late for its turn");
        assert_eq!(turn(1, 14, false, false), None);
        assert_eq!(turn(1, 0, false, false), Some((ms(15), ms(1))), "slow work");
        // (a wait just after the preparation is still a stall)
        turn(1, 15, true, true);
        assert_eq!(turn(20, 0, false, false), Some((ms(20), ms(20))));
        assert_eq!((2..=300).filter(|_| turn(20, 0, false, false).is_some()).count(), 19 + 3);
        turn(1, 0, true, false);
        assert!(turn(20, 0, false, false).is_some(), "the next over's first");
    }

    /// What moves in amplitude goes out as it was made, at the level it was sent: nothing brings it up to the ALC.
    #[test]
    fn a_varying_envelope_goes_out_at_its_level() {
        let peak = |envelope: Envelope, level_db: f32| {
            let req = DataReq { envelope, level_db, ..data_req(1, tone(1.0), Instant::now()) };
            let p = data_params(&req);
            assert_eq!((p.low_hz, p.high_hz), (100.0, 3_000.0));
            let mut c = TxChain::new(p);
            let (mut z, mut alc) = (Vec::new(), 0f32);
            let amp = 10f32.powf((level_db - 6.0) / 20.0);
            // (a start without an edge, as an encoder's is: the band-pass goes over at one)
            let rise = |i: usize| 0.5 - 0.5 * (std::f32::consts::PI * (i as f32 / 960.0).min(1.0)).cos();
            let audio: Vec<f32> = req.audio.iter().enumerate().map(|(i, v)| v * amp * rise(i)).collect();
            for x in audio.chunks_exact(dsp::tx::BLOCK) {
                alc = alc.min(c.process(x, &mut z).alc_db);
            }
            let pk = z[z.len() / 2..].iter().map(|v| v.norm()).fold(0f32, f32::max);
            (20.0 * pk.log10(), alc)
        };
        for (level, out) in [(0.0, -1.5), (-3.0, -4.5), (-10.0, -11.5)] {
            let (pk, alc) = peak(Envelope::Varying, level);
            assert!((pk - out).abs() < 0.15 && alc > -0.02, "{level} dB: {pk:.2} dBFS, ALC {alc:.2}");
        }
        let (pk, _) = peak(Envelope::Constant, 0.0);
        assert!((pk + 0.5).abs() < 0.2, "{pk:.2} dBFS");
        // Its peaks known: as high as a constant envelope's, and still at the level it's sent.
        for (level, out) in [(0.0, -0.5), (-3.0, -3.5), (-10.0, -10.5)] {
            let (pk, alc) = peak(Envelope::Peaked, level);
            assert!((pk - out).abs() < 0.15 && alc > -0.02, "{level} dB: {pk:.2} dBFS, ALC {alc:.2}");
        }
    }

    /// The amplitude and phase of `z` at `hz` (48 kHz).
    fn at_hz(z: &[Complex32], hz: f64) -> num_complex::Complex64 {
        let w = -std::f64::consts::TAU * hz / 48_000.0;
        z.iter()
            .enumerate()
            .map(|(i, v)| {
                num_complex::Complex64::new(v.re as f64, v.im as f64)
                    * num_complex::Complex64::from_polar(1.0, w * i as f64)
            })
            .sum::<num_complex::Complex64>()
            / z.len() as f64
    }

    /// What an FM receiver hears (1 = `deviation` Hz).
    fn discriminate(z: &[Complex32], deviation: f64) -> Vec<Complex32> {
        let k = std::f64::consts::TAU * deviation / 48_000.0;
        z.windows(2).map(|w| Complex32::new(((w[1] * w[0].conj()).arg() as f64 / k) as f32, 0.0)).collect()
    }

    /// Each emission on the air as an ordinary receiver has it: the upper sideband's audio above the carrier, the
    /// lower's mirrored under it, FM's at its deviation, flat; and the level, the transmitter's power in all three.
    #[test]
    fn a_data_transmission_goes_out_in_each_emission() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        let mut ev = events(&f);
        f.tx.cmd.send(TxCmd::Config(TxConfig::default())).unwrap();
        let before = TxSpec { freq_hz: 14.2e6, ..TxSpec::default() };
        f.tx.cmd.send(TxCmd::Spec(before)).unwrap();
        // (1200 baud's tones, the second 6 dB down)
        let audio: Arc<Vec<f32>> = Arc::new(
            (0..48_000)
                .map(|i| {
                    let t = i as f64 / 48_000.0 * std::f64::consts::TAU;
                    ((t * 1_200.0).sin() * 0.6 + (t * 2_200.0).sin() * 0.3) as f32
                })
                .collect(),
        );
        for (id, emission) in
            [(1, Emission::Usb), (2, Emission::Lsb), (3, Emission::Fm { deviation_hz: 3_000.0 })].into_iter()
        {
            let at = Instant::now() + DATA_LEAD + Duration::from_millis(50);
            // (FM's filter is its deviation and the audio's top either side: some room over the tones keeps the outer
            // sidebands, which bend the audio when they go)
            let high_hz = if matches!(emission, Emission::Fm { .. }) { 5_000.0 } else { 3_000.0 };
            let req = DataReq {
                emission,
                envelope: Envelope::Varying,
                freq_hz: 14.1e6,
                low_hz: 300.0,
                high_hz,
                ..data_req(id, audio.clone(), at)
            };
            f.tx.cmd.send(TxCmd::Data(req)).unwrap();
            wait_for(&mut ev, id, DataState::OnAir, 2.0);
            let on = f.tx.status.lock().on_air.clone().unwrap();
            assert_eq!((on.freq_hz, on.low_hz, on.high_hz), (14.1e6, 300.0, high_hz));
            wait_for(&mut ev, id, DataState::Done, 3.0);
            let z: Vec<Complex32> = {
                let g = f.dgrams.lock();
                let b = g.last().unwrap().burst;
                g.iter()
                    .filter(|d| d.burst == b)
                    // (the radio's own way round: the spectrum as on the air is its conjugate)
                    .flat_map(|d| d.iq.iter().map(|&(i, q)| Complex32::new(i as f32, -(q as f32)) / 32_767.0))
                    .collect()
            };
            // (half a second of it, from the middle)
            // (and a sample more for FM: the differences between them are whole turns of its tones)
            let more = &z[z.len() / 2 - 12_000..=z.len() / 2 + 12_000];
            let z = &more[..24_000];
            let db = |v: f64| 20.0 * v.max(1e-9).log10();
            let level = |hz: f64| db(at_hz(z, hz).norm());
            match emission {
                Emission::Fm { .. } => {
                    // (the power: a steady carrier 6 dB under full, its 0.5 dB of headroom besides; a little ripple as
                    // the outermost sidebands go)
                    let (lo, hi) = z.iter().fold((9f32, 0f32), |(a, b), v| (a.min(v.norm()), b.max(v.norm())));
                    assert!((db(lo as f64) + 6.5).abs() < 0.4 && (db(hi as f64) + 6.5).abs() < 0.2, "{lo} {hi}");
                    let a = discriminate(more, 3_000.0);
                    let (one, two) = (2.0 * at_hz(&a, 1_200.0).norm(), 2.0 * at_hz(&a, 2_200.0).norm());
                    assert!((one - 0.6).abs() < 0.005 && (two - 0.3).abs() < 0.005, "FM's audio {one:.4} {two:.4}");
                    let p: f64 = a.iter().map(|v| (v.re as f64).powi(2)).sum::<f64>() / a.len() as f64;
                    let rest = p - one * one / 2.0 - two * two / 2.0;
                    assert!(
                        10.0 * (rest.max(1e-12) / p).log10() < -40.0,
                        "distortion {:.1} dB",
                        10.0 * (rest / p).log10()
                    );
                }
                _ => {
                    let side = if emission == Emission::Lsb { -1.0 } else { 1.0 };
                    // (0.6 at −6 dB, 1.5 dB of headroom)
                    assert!(
                        (level(side * 1_200.0) - (db(0.6) - 7.5)).abs() < 0.1,
                        "{emission:?} {}",
                        level(side * 1_200.0)
                    );
                    assert!(
                        (level(side * 2_200.0) - (db(0.3) - 7.5)).abs() < 0.1,
                        "{emission:?} {}",
                        level(side * 2_200.0)
                    );
                    for hz in [1_200.0, 2_200.0] {
                        let image = level(-side * hz) - level(side * 1_200.0);
                        assert!(image < -65.0, "{emission:?}: the other sideband at {image:.1} dB");
                    }
                }
            }
            // ...and the transmitter's own mode and frequency back after it.
            std::thread::sleep(Duration::from_millis(100));
            assert_eq!(f.tx.status.lock().freq_hz, 14.2e6);
        }
        // Each is held to the band by where it goes: LSB at the bottom edge, USB at the top one, and FM either side.
        let limit = |id: u32, emission: Emission, freq_hz: f64| {
            let at = Instant::now() + DATA_LEAD;
            DataReq { emission, freq_hz, low_hz: 300.0, high_hz: 2_700.0, ..data_req(id, audio.clone(), at) }
        };
        let fm = Emission::Fm { deviation_hz: 3_000.0 };
        for (id, emission, hz) in
            [(10, Emission::Lsb, 14.002e6), (11, Emission::Usb, 14.349e6), (12, fm, 14.005e6), (13, fm, 14.345e6)]
        {
            f.tx.cmd.send(TxCmd::Data(limit(id, emission, hz))).unwrap();
            let e = wait_for(&mut ev, id, DataState::Refused, 1.0);
            assert!(e.last().unwrap().reason.contains("outside the bands"), "{e:?}");
        }
        for (id, emission, hz) in [(20, Emission::Usb, 14.002e6), (21, Emission::Lsb, 14.349e6), (22, fm, 14.006e6)] {
            f.tx.cmd.send(TxCmd::Data(limit(id, emission, hz))).unwrap();
            wait_for(&mut ev, id, DataState::OnAir, 1.0);
            f.tx.cmd.send(TxCmd::DataCancel { id, now: true }).unwrap();
            wait_for(&mut ev, id, DataState::Cancelled, 1.0);
        }
        let _ = f.tx.cmd.send(TxCmd::Stop);
    }

    /// 9600 baud's audio through FM: flat in level and phase from almost nothing to 7 kHz, so its eye is as it was made.
    #[test]
    fn fm_passes_a_9600_baud_modems_audio_as_it_is() {
        let dev = 2_400.0;
        let req = DataReq {
            emission: Emission::Fm { deviation_hz: dev as f32 },
            high_hz: 8_000.0,
            level_db: 0.0,
            ..data_req(1, tone(0.1), Instant::now())
        };
        let run = |x: &[f32]| {
            let mut c = TxChain::new(data_params(&req));
            let (amp, out) = data_gains(&req);
            assert_eq!(out, 1.0);
            let mut z = Vec::new();
            for b in x.chunks_exact(dsp::tx::BLOCK) {
                let x: Vec<f32> = b.iter().map(|v| v * amp).collect();
                let m = c.process(&x, &mut z);
                // (the outermost sidebands of a 7 kHz tone at 2.2 kHz of deviation fall outside the last filter: a
                // ripple in the envelope, which an FM receiver doesn't hear)
                assert!(m.alc_db > -0.6, "the ALC took {:.3} dB", m.alc_db);
            }
            (discriminate(&z, dev), c.delay())
        };
        for hz in [3.0, 10.0, 50.0, 300.0, 1_000.0, 2_400.0, 4_800.0, 6_000.0, 7_000.0] {
            // (the top of its spectrum is weak: loud there, its second sidebands would fall outside the last filter)
            let amp = if hz > 5_000.0 { 0.2 } else { 0.9 };
            let x: Vec<f32> =
                (0..96_000).map(|i| (std::f64::consts::TAU * hz * i as f64 / 48_000.0).sin() as f32 * amp).collect();
            let (a, d) = run(&x);
            // (whole cycles of each, one second)
            let from = 40_000;
            let x: Vec<Complex32> = x.iter().map(|&v| Complex32::new(v, 0.0)).collect();
            let g = at_hz(&a[from..from + 48_000], hz) / at_hz(&x[from - d..from - d + 48_000], hz);
            let db = 20.0 * g.norm().log10();
            assert!(db.abs() < 0.1, "{hz} Hz: {db:.3} dB");
            // Phase: a delay, the same at every frequency (`delay()`'s, to a few samples), to half a degree.
            let late = -g.arg() / (std::f64::consts::TAU * hz) * 48_000.0;
            assert!((late + 3.0).abs() * hz * 360.0 / 48_000.0 < 0.5, "{hz} Hz: {late:.3} samples off");
            println!("{hz} Hz: {db:+.4} dB, {late:+.3} samples");
        }
        // A scrambled bit stream at 9600 baud (every byte value of a frame): what comes out is what went in, delayed.
        let mut lfsr = 0x1ffffu32;
        let bits: Vec<f32> = (0..9_600)
            .map(|_| {
                let b = (lfsr ^ (lfsr >> 5)) & 1;
                lfsr = lfsr >> 1 | b << 16;
                if b == 1 { 0.8 } else { -0.8 }
            })
            .collect();
        // (raised-cosine shaped by a 5-sample-a-bit mean twice: its spectrum gone by the chain's edge)
        let x: Vec<f32> = (0..48_000).map(|i| bits[i / 5]).collect();
        let smooth = |x: &[f32]| -> Vec<f32> {
            (0..x.len()).map(|i| (0..5).map(|k| x[i.saturating_sub(k)]).sum::<f32>() / 5.0).collect()
        };
        let x = smooth(&smooth(&smooth(&x)));
        let (a, d) = run(&x);
        let d = d - 3;
        let (mut e, mut p) = (0f64, 0f64);
        for i in 20_000..40_000 {
            e += (a[i].re as f64 - x[i - d] as f64).powi(2);
            p += (x[i - d] as f64).powi(2);
        }
        let err = 10.0 * (e / p).log10();
        println!("what's bent: {err:.1} dB");
        assert!(err < -30.0, "what's bent: {err:.1} dB");
    }

    #[test]
    fn streamed_transmissions_with_a_fake_radio() {
        // A stream: a tone for `n` samples (None: until stopped), then ended; told its lag.
        struct Tone {
            n: Option<usize>,
            i: usize,
            lag: Arc<Mutex<u64>>,
        }
        impl DataStream for Tone {
            fn fill(&mut self, out: &mut [f32]) -> usize {
                let k = self.n.map_or(out.len(), |n| (n - self.i.min(n)).min(out.len()));
                for (j, o) in out[..k].iter_mut().enumerate() {
                    *o = (2.0 * std::f32::consts::PI * 1_500.0 * (self.i + j) as f32 / 48_000.0).sin();
                }
                self.i += k;
                k
            }
            fn set_lag(&mut self, samples: u64) {
                *self.lag.lock() = samples;
            }
            fn text(&self) -> String {
                "tone".into()
            }
        }
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        let mut ev = events(&f);
        f.tx.cmd.send(TxCmd::Spec(TxSpec { freq_hz: 7.1e6, ..TxSpec::default() })).unwrap();
        let req = |id: u32, n: Option<usize>, lag: &Arc<Mutex<u64>>| {
            let s: Arc<Mutex<dyn DataStream>> = Arc::new(Mutex::new(Tone { n, i: 0, lag: lag.clone() }));
            DataReq {
                stream: Some(Stream(s)),
                ..data_req(id, Arc::new(Vec::new()), Instant::now() + DATA_LEAD + Duration::from_millis(50))
            }
        };

        // Its whole stream on the air, then done (open-ended while it goes); told how far ahead of the air it's read.
        let lag = Arc::new(Mutex::new(0));
        f.tx.cmd.send(TxCmd::Data(req(1, Some(48_000), &lag))).unwrap();
        let seen = wait_for(&mut ev, 1, DataState::Done, 4.0);
        assert!(seen.iter().all(|e| e.end.is_none() || e.state == DataState::Done), "open-ended");
        assert!((4_800..20_000).contains(&*lag.lock()), "lag {}", lag.lock());
        let g = f.dgrams.lock();
        let b = g.last().unwrap().burst;
        let loud: usize = g.iter().filter(|d| d.burst == b).map(|d| d.loud.iter().filter(|&&l| l).count()).sum();
        drop(g);
        assert!((46_000..50_000).contains(&loud), "{loud} samples of signal");
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(f.tx.status.lock().reason.as_deref(), Some(DATA_SENT));

        // One that doesn't end: on the air until stopped, then faded off at once.
        f.tx.cmd.send(TxCmd::Data(req(2, None, &lag))).unwrap();
        wait_for(&mut ev, 2, DataState::OnAir, 1.5);
        std::thread::sleep(Duration::from_millis(500));
        let t = Instant::now();
        f.tx.cmd.send(TxCmd::DataCancel { id: 2, now: true }).unwrap();
        wait_for(&mut ev, 2, DataState::Cancelled, 1.0);
        assert!(t.elapsed() < Duration::from_millis(400), "{:?} to stop", t.elapsed());
        std::thread::sleep(Duration::from_millis(50));
        let _ = f.tx.cmd.send(TxCmd::Stop);
    }

    #[test]
    fn a_transmission_the_radios_clock_stops_ends_with_its_reason() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        let mut ev = events(&f);
        f.tx.cmd.send(TxCmd::Spec(TxSpec { freq_hz: 14.118e6, ..TxSpec::default() })).unwrap();
        f.tx.cmd.send(TxCmd::Data(data_req(1, tone(5.0), Instant::now() + Duration::from_millis(300)))).unwrap();
        wait_for(&mut ev, 1, DataState::OnAir, 1.5);
        std::thread::sleep(Duration::from_millis(300));
        f.faults.store(1 << 11, Ordering::SeqCst);
        let e = wait_for(&mut ev, 1, DataState::Failed, 1.0);
        assert_eq!(e.last().unwrap().reason, "radio: clock");
        assert!(!f.tx.status.lock().ptt);
    }

    #[test]
    fn a_transmission_the_radio_drops_ends_with_its_reason() {
        // (the gateware's own trips leave TX allowed: only the fault bit and its state say the burst has gone)
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        let mut ev = events(&f);
        f.tx.cmd.send(TxCmd::Spec(TxSpec { freq_hz: 14.118e6, ..TxSpec::default() })).unwrap();
        f.tx.cmd.send(TxCmd::Data(data_req(1, tone(5.0), Instant::now() + Duration::from_millis(300)))).unwrap();
        wait_for(&mut ev, 1, DataState::OnAir, 1.5);
        std::thread::sleep(Duration::from_millis(300));
        let t = Instant::now();
        f.faults.store(1 << 7, Ordering::SeqCst);
        let e = wait_for(&mut ev, 1, DataState::Failed, 1.0);
        let took = t.elapsed();
        assert!(took < Duration::from_millis(300), "{took:?} to notice");
        assert_eq!(e.last().unwrap().reason, "radio: reflected power");
        assert!(!f.tx.status.lock().ptt);
        // nothing more sent into it (its abort aside)
        std::thread::sleep(Duration::from_millis(200));
        let after = t + took + Duration::from_millis(50);
        let g = f.dgrams.lock();
        let b = g.last().unwrap().burst;
        let late = g.iter().filter(|d| d.burst == b && d.at > after && d.flags & proto::hlt1::ABORT == 0).count();
        drop(g);
        assert_eq!(late, 0, "datagrams sent after the radio dropped the burst");
        // the next over (the faults cleared at its key-on) goes out whole
        f.faults.store(0, Ordering::SeqCst);
        let (otx, mut overs) = tokio::sync::mpsc::unbounded_channel();
        f.tx.overs.lock().push(otx);
        // (and the monitor hearing it as sent)
        let (mtx, mut mon) = tokio::sync::mpsc::channel(500);
        f.tx.monitor_sent.lock().push(mtx);
        f.tx.cmd.send(TxCmd::Data(data_req(2, tone(0.5), Instant::now() + Duration::from_millis(300)))).unwrap();
        wait_for(&mut ev, 2, DataState::Done, 3.0);
        f.tx.monitor_sent.lock().clear();
        let mut chunks = Vec::new();
        while let Ok(a) = mon.try_recv() {
            chunks.push(a);
        }
        // whole 20 ms blocks (the monitor's codec takes no other), the tone in them
        assert!(chunks.len() >= 15, "{} chunks", chunks.len());
        assert!(chunks.iter().all(|a| a.len() == BLOCK), "{:?}", chunks.iter().map(Vec::len).collect::<Vec<_>>());
        assert!(chunks.iter().any(|a| a.iter().fold(0f32, |m, v| m.max(v.abs())) > 0.05));
        // its record, for the TX log
        let end = Instant::now() + Duration::from_secs(1);
        let rec = loop {
            if let Ok(r) = overs.try_recv() {
                break r;
            }
            assert!(Instant::now() < end, "no record of the over");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(
            (rec.mode.as_str(), rec.label.as_str(), rec.result.as_str(), rec.cut, rec.level_db),
            ("TEST", "test", DATA_SENT, false, -6.0)
        );
        assert!((0.4..1.5).contains(&rec.duration_s), "{}", rec.duration_s);
        assert!(rec.freq_hz == 14.074e6 && rec.start_ms > 1_700_000_000_000);
        assert!(rec.series.len() >= 4 && rec.series.iter().any(|b| b.mic_dbfs.is_finite()), "{:?}", rec.series);
        assert_eq!(rec.spectrum.len(), SPEC_POINTS);
        assert!(rec.mic_max.is_finite() && rec.out_dbfs.is_finite());
        // an underrun the radio unkeys for (the samples came late and its FIFO ran dry; gateware before v0.4.1, or
        // one of 200 ms): the same
        f.tx.cmd.send(TxCmd::Data(data_req(3, tone(5.0), Instant::now() + Duration::from_millis(300)))).unwrap();
        wait_for(&mut ev, 3, DataState::OnAir, 1.5);
        std::thread::sleep(Duration::from_millis(300));
        f.faults.store(UNDERRUN, Ordering::SeqCst);
        let e = wait_for(&mut ev, 3, DataState::Failed, 1.0);
        assert_eq!(e.last().unwrap().reason, "radio: underrun (the samples came too late)");
        f.faults.store(0, Ordering::SeqCst);
        // one it rides through, keyed still: the transmission goes on to its end
        f.rides.store(true, Ordering::SeqCst);
        f.tx.cmd.send(TxCmd::Data(data_req(4, tone(1.0), Instant::now() + Duration::from_millis(300)))).unwrap();
        wait_for(&mut ev, 4, DataState::OnAir, 1.5);
        std::thread::sleep(Duration::from_millis(300));
        f.faults.store(UNDERRUN, Ordering::SeqCst);
        let e = wait_for(&mut ev, 4, DataState::Done, 3.0);
        assert!(e.iter().all(|e| e.id != 4 || e.state != DataState::Failed), "{:?}", e.last());
        f.faults.store(0, Ordering::SeqCst);
        f.rides.store(false, Ordering::SeqCst);
    }

    #[test]
    fn a_host_held_up_past_the_fifo_moves_the_timeline_by_the_dry_time() {
        // in step, or behind by less than the FIFO holds: nothing
        assert_eq!(ran_dry(48_360, 48_000), None);
        assert_eq!(ran_dry(48_000 + 1_440, 48_000), None);
        // held up 50 ms (2400 samples): the FIFO (1440) lasted 30 ms, dry 20 ms; the catch-up refills it to 1440
        assert_eq!(ran_dry(48_000 + 2_400, 48_000), Some(960));
    }

    #[test]
    fn drive_and_level_act_during_a_data_transmission() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        let mut ev = events(&f);
        let spec = TxSpec { freq_hz: 7.1e6, drive_db: 0.0, drive4: 15, ..TxSpec::default() };
        f.tx.cmd.send(TxCmd::Spec(spec.clone())).unwrap();
        f.tx.cmd.send(TxCmd::Data(data_req(1, tone(2.0), Instant::now() + Duration::from_millis(400)))).unwrap();
        wait_for(&mut ev, 1, DataState::OnAir, 2.0);
        std::thread::sleep(Duration::from_millis(600));
        let _ = f.writes.try_iter().count();
        // Level 12 dB down and Drive 10, mid-over: the samples drop 12 dB within a datagram or two, the radio's
        // drive register is written while keyed; the carrier stays the transmission's own (7.1 MHz is the same here).
        let at = Instant::now();
        f.tx.cmd.send(TxCmd::Spec(TxSpec { drive_db: -12.0, drive4: 10, ..spec.clone() })).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let d4: Vec<Write> = f.writes.try_iter().filter(|w| w.0 == 0x09).collect();
        assert_eq!(d4, [proto::tx_drive(10, true)], "the drive register written once, keyed");
        wait_for(&mut ev, 1, DataState::Done, 3.0);
        let g = f.dgrams.lock();
        let b = g.last().unwrap().burst;
        let peaks = |from: Instant, to: Instant| -> f32 {
            let v: Vec<f32> = g
                .iter()
                .filter(|d| d.burst == b && d.at >= from && d.at < to && d.peak > 0.0)
                .map(|d| d.peak)
                .collect();
            v.iter().sum::<f32>() / v.len().max(1) as f32
        };
        let before = peaks(at - Duration::from_millis(300), at - Duration::from_millis(50));
        let after = peaks(at + Duration::from_millis(150), at + Duration::from_millis(600));
        let drop_db = 20.0 * (before / after).log10();
        assert!((11.0..13.0).contains(&drop_db), "{before:.0} → {after:.0}: {drop_db:.1} dB");
        drop(g);
    }

    #[test]
    fn data_transmissions_with_a_fake_radio() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        let mut ev = events(&f);
        let status = || f.tx.status.lock().clone();
        f.tx.cmd.send(TxCmd::Spec(TxSpec { freq_hz: 7.1e6, ..TxSpec::default() })).unwrap();

        // On time: queued, keyed DATA_LEAD ahead, its signal on the air at its time (sent the radio's FIFO ahead of
        // it), done with no lease renewals; the transmitter's own frequency back afterwards.
        let at = Instant::now() + Duration::from_millis(600);
        f.tx.cmd.send(TxCmd::Data(data_req(1, tone(1.0), at))).unwrap();
        let seen = wait_for(&mut ev, 1, DataState::Done, 3.0);
        let states: Vec<DataState> = seen.iter().map(|e| e.state).collect();
        assert_eq!(states, [DataState::Queued, DataState::Armed, DataState::OnAir, DataState::Done]);
        {
            // (a burst the radio takes: a new number, starting at sample 0, its samples in order with no gaps)
            let g = f.dgrams.lock();
            let b = g.last().unwrap().burst;
            let mine: Vec<&Dgram> = g.iter().filter(|d| d.burst == b).collect();
            assert_eq!(mine[0].index, 0, "the burst's first datagram");
            assert!(mine.iter().all(|d| d.allowed), "every datagram after the radio allowed TX");
            assert!(mine.windows(2).all(|w| w[1].index == w[0].index + w[0].keys.len() as u32), "in order, no gaps");
            assert!(g.iter().rev().skip(mine.len()).all(|d| d.burst != b), "a new burst number");
        }
        let sent = first_loud(&f).expect("a signal");
        let on_air = sent + Duration::from_secs_f64(FIFO_TARGET / 48_000.0);
        let err_ms = if on_air >= at { (on_air - at).as_secs_f64() } else { -(at - on_air).as_secs_f64() } * 1e3;
        assert!(err_ms.abs() < 15.0, "on the air {err_ms:+.1} ms from its time");
        assert!(!status().ptt && f.tx.status.lock().data.as_ref().unwrap().state == DataState::Done);
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(f.tx.status.lock().reason.as_deref(), Some(DATA_SENT));

        // Late (its start 1 s ago): started part way in, so the over is about 1 s shorter than the waveform.
        let at = Instant::now() - Duration::from_secs(1);
        f.tx.cmd.send(TxCmd::Data(data_req(2, tone(2.0), at))).unwrap();
        wait_for(&mut ev, 2, DataState::Done, 3.0);
        let g = f.dgrams.lock();
        let b = g.last().unwrap().burst;
        let loud: usize = g.iter().filter(|d| d.burst == b).map(|d| d.loud.iter().filter(|&&l| l).count()).sum();
        drop(g);
        assert!((40_000..56_000).contains(&loud), "{loud} samples of signal");

        // Too late (all of it in the past): refused.
        f.tx.cmd.send(TxCmd::Data(data_req(3, tone(0.5), Instant::now() - Duration::from_secs(2)))).unwrap();
        let e = wait_for(&mut ev, 3, DataState::Refused, 1.0);
        assert!(e.last().unwrap().reason.contains("too late"));

        // Replaced while queued: the new one goes; a second id while one is on the air is refused; cancelled now: faded
        // off at once.
        let at = Instant::now() + Duration::from_millis(400);
        f.tx.cmd.send(TxCmd::Data(data_req(4, tone(5.0), at))).unwrap();
        f.tx.cmd.send(TxCmd::Data(data_req(5, tone(5.0), at))).unwrap();
        let e = wait_for(&mut ev, 4, DataState::Cancelled, 1.0);
        assert_eq!(e.last().unwrap().reason, "replaced");
        wait_for(&mut ev, 5, DataState::OnAir, 1.5);
        f.tx.cmd.send(TxCmd::Data(data_req(6, tone(1.0), Instant::now()))).unwrap();
        let e = wait_for(&mut ev, 6, DataState::Refused, 1.0);
        assert!(e.last().unwrap().reason.contains("another"));
        let t = Instant::now();
        f.tx.cmd.send(TxCmd::DataCancel { id: 5, now: true }).unwrap();
        wait_for(&mut ev, 5, DataState::Cancelled, 1.0);
        assert!(t.elapsed() < Duration::from_millis(400), "{:?} to stop", t.elapsed());
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(f.tx.status.lock().reason.as_deref(), Some("data cancelled"));

        // The operator wins: PTT while one's on the air stops it.
        f.tx.cmd.send(TxCmd::Data(data_req(7, tone(5.0), Instant::now() + Duration::from_millis(300)))).unwrap();
        wait_for(&mut ev, 7, DataState::OnAir, 1.5);
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        let e = wait_for(&mut ev, 7, DataState::Cancelled, 1.0);
        assert!(e.last().unwrap().reason.contains("operator"));

        // A spec sent while one has the transmitter waits for it (taken as the one it goes back to: it ends normally).
        std::thread::sleep(Duration::from_millis(300));
        f.tx.cmd.send(TxCmd::Data(data_req(8, tone(0.5), Instant::now() + Duration::from_millis(300)))).unwrap();
        wait_for(&mut ev, 8, DataState::OnAir, 1.5);
        f.tx.cmd.send(TxCmd::Spec(TxSpec { freq_hz: 3.6e6, ..TxSpec::default() })).unwrap();
        wait_for(&mut ev, 8, DataState::Done, 2.0);

        // Changed on the air (to the same tone, the other way up: the worst step): crossfaded, never above its level.
        std::thread::sleep(Duration::from_millis(300));
        let at = Instant::now() + Duration::from_millis(300);
        f.tx.cmd.send(TxCmd::Data(data_req(9, tone(1.2), at))).unwrap();
        wait_for(&mut ev, 9, DataState::OnAir, 1.5);
        std::thread::sleep(Duration::from_millis(300));
        let flipped = Arc::new(tone(1.2).iter().map(|v| -v).collect::<Vec<f32>>());
        f.tx.cmd.send(TxCmd::Data(data_req(9, flipped, at))).unwrap();
        wait_for(&mut ev, 9, DataState::Done, 2.0);
        {
            let g = f.dgrams.lock();
            let b = g.last().unwrap().burst;
            // (from 50 ms in to 50 ms before its end: the test's tone starts and stops abruptly, and rings in the
            // filter there; a real waveform's ends are ramped)
            let mut peaks: Vec<f32> =
                g.iter().filter(|d| d.burst == b).map(|d| d.peak).skip_while(|&p| p == 0.0).skip(7).collect();
            peaks.truncate(peaks.iter().rposition(|&p| p > 1_000.0).unwrap_or(0).saturating_sub(7));
            let steady = peaks[2];
            let most = peaks.iter().copied().fold(0.0, f32::max);
            assert!(most <= steady * 1.02, "peak {most:.0} against {steady:.0} steady");
        }

        // Changed on the air to another frequency (another station answered, the Tx frequency moved): the passband
        // goes with it, the new tone out at the old one's level (not left outside the old passband).
        std::thread::sleep(Duration::from_millis(300));
        let at_hz = |hz: f32, secs: f64| {
            Arc::new(
                (0..(secs * 48_000.0) as usize)
                    .map(|i| (2.0 * std::f32::consts::PI * hz * i as f32 / 48_000.0).sin())
                    .collect::<Vec<f32>>(),
            )
        };
        let narrow = |id: u32, hz: f32, at: Instant| DataReq {
            low_hz: hz - 250.0,
            high_hz: hz + 250.0,
            ..data_req(id, at_hz(hz, 1.5), at)
        };
        let at = Instant::now() + Duration::from_millis(300);
        f.tx.cmd.send(TxCmd::Data(narrow(10, 1_300.0, at))).unwrap();
        wait_for(&mut ev, 10, DataState::OnAir, 1.5);
        std::thread::sleep(Duration::from_millis(400));
        f.tx.cmd.send(TxCmd::Data(narrow(10, 2_400.0, at))).unwrap();
        wait_for(&mut ev, 10, DataState::Done, 2.5);
        {
            let g = f.dgrams.lock();
            let b = g.last().unwrap().burst;
            let peaks: Vec<f32> = g.iter().filter(|d| d.burst == b).map(|d| d.peak).skip_while(|&p| p == 0.0).collect();
            let on: Vec<f32> = peaks.iter().copied().filter(|&p| p > 1_000.0).collect();
            let (before, after) = (on[on.len() / 5], on[on.len() * 4 / 5]);
            assert!(after > before * 0.9, "after the change {after:.0}, before {before:.0}");
        }
        std::thread::sleep(Duration::from_millis(50));
        let _ = f.tx.cmd.send(TxCmd::Stop);
    }

    fn ext(freq_hz: f64, drive4: u8) -> TxCmd {
        TxCmd::ExtKey(Some(ExtSpec { freq_hz, drive4, mode: "HPSDR".into(), label: "prog".into() }))
    }

    /// A program's I/Q for `secs`: a tone at `hz` of magnitude `amp`, 10 ms at a time (it renews the lease).
    fn ext_feed(f: &Fake, hz: f32, amp: f32, secs: f64, phase: &mut f32) {
        let end = Instant::now() + Duration::from_secs_f64(secs);
        while Instant::now() < end {
            let v: Vec<Complex32> = (0..480)
                .map(|_| {
                    *phase += 2.0 * std::f32::consts::PI * hz / 48_000.0;
                    Complex32::from_polar(amp, *phase)
                })
                .collect();
            f.tx.cmd.send(TxCmd::ExtIq(v)).unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Wait (up to 2 s) until the status says so.
    fn until(f: &Fake, what: &str, ok: impl Fn(&TxStatus) -> bool) {
        let end = Instant::now() + Duration::from_secs(2);
        while !ok(&f.tx.status.lock()) {
            assert!(Instant::now() < end, "{what}: {:?}", f.tx.status.lock().reason);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_mismatch_in_the_overs_grace_backs_off_and_trips_once_its_over() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        *f.load.lock() = Some((5.0, 1.2));
        let amp = |state: crate::amp::State, fwd_w: f32, swr: f32| {
            let st = crate::amp::Status {
                link: crate::amp::Link::Up,
                model: "ACOM 700S".into(),
                state,
                band: 1 << 5,
                fwd_w,
                swr,
                ..Default::default()
            };
            *f.amp.lock() = st.now(Instant::now(), true);
        };
        amp(crate::amp::State::Operate, 0.0, 0.0);
        f.tx.cmd.send(TxCmd::Config(TxConfig { swr_grace_s: 1.0, ..TxConfig::default() })).unwrap();
        let mut phase = 0.0;
        f.tx.cmd.send(ext(14.074e6, 15)).unwrap();
        until(&f, "keyed", |s| s.ptt);
        // A tuner recalling its setting: 3.5:1 for the over's first 0.7 s, under its grace: on the air, backed off.
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(700) {
            amp(crate::amp::State::Transmitting, 120.0, 3.5);
            ext_feed(&f, 1_000.0, 0.5, 0.02, &mut phase);
        }
        let st = f.tx.status.lock().clone();
        assert!(st.ptt && st.backoff_db < -2.0, "in the grace: backed off, not cut: {st:?}");
        // Still mismatched once the grace has gone: cut.
        while f.tx.status.lock().ptt && t0.elapsed() < Duration::from_secs(3) {
            amp(crate::amp::State::Transmitting, 120.0, 3.5);
            ext_feed(&f, 1_000.0, 0.5, 0.02, &mut phase);
        }
        let st = f.tx.status.lock().clone();
        assert!(!st.ptt && st.reason.as_deref().unwrap_or("").contains("SWR 3.5:1"), "{st:?}");
        assert!((0.9..1.6).contains(&t0.elapsed().as_secs_f32()), "{:?}", t0.elapsed());
        f.tx.cmd.send(TxCmd::ExtKey(None)).unwrap();
    }

    #[test]
    fn a_mismatch_past_the_amplifier_backs_off_and_trips() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        // The radio's own bridge sees the amplifier's input, a good match.
        *f.load.lock() = Some((5.0, 1.2));
        let amp = |state: crate::amp::State, fwd_w: f32, swr: f32| {
            let st = crate::amp::Status {
                link: crate::amp::Link::Up,
                model: "ACOM 700S".into(),
                state,
                band: 1 << 5,
                fwd_w,
                swr,
                ..Default::default()
            };
            *f.amp.lock() = st.now(Instant::now(), true);
        };
        amp(crate::amp::State::Operate, 0.0, 0.0);
        // (no grace: the trip at once, as with no tuner to wait for)
        f.tx.cmd.send(TxCmd::Config(TxConfig { swr_grace_s: 0.0, ..TxConfig::default() })).unwrap();
        let mut phase = 0.0;
        // Transmitting into 2.5:1 past it: backed off, not tripped.
        f.tx.cmd.send(ext(14.074e6, 15)).unwrap();
        until(&f, "keyed", |s| s.ptt);
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(600) {
            amp(crate::amp::State::Transmitting, 120.0, 2.5);
            ext_feed(&f, 1_000.0, 0.5, 0.05, &mut phase);
        }
        let st = f.tx.status.lock().clone();
        assert!(st.ptt && st.backoff_db < -2.0, "backed off: {st:?}");
        // Over the trip (3:1): cut, latched, naming the amplifier's output.
        let t1 = Instant::now();
        while f.tx.status.lock().ptt && t1.elapsed() < Duration::from_secs(1) {
            amp(crate::amp::State::Transmitting, 120.0, 3.5);
            ext_feed(&f, 1_000.0, 0.5, 0.02, &mut phase);
        }
        let st = f.tx.status.lock().clone();
        assert!(
            !st.ptt && st.reason.as_deref().unwrap_or("").contains("SWR 3.5:1 at the amplifier's output"),
            "{st:?}"
        );
        assert!(t1.elapsed() < Duration::from_millis(500), "{:?}", t1.elapsed());
        f.tx.cmd.send(TxCmd::ExtKey(None)).unwrap();
        // (held: a program keying again is refused until acknowledged; a tune acknowledges an SWR trip)
        std::thread::sleep(Duration::from_millis(100));
        f.tx.cmd.send(ext(14.074e6, 15)).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let st = f.tx.status.lock().clone();
        assert!(!st.ptt && st.reason.as_deref().unwrap_or("").contains("acknowledge"), "{st:?}");
        f.tx.cmd.send(TxCmd::ExtKey(None)).unwrap();
        amp(crate::amp::State::Standby, 0.0, 0.0);
        let _ = f.writes.try_iter().count();
        f.tx.cmd.send(TxCmd::Renew).unwrap();
        f.tx.cmd.send(TxCmd::Tune(true)).unwrap();
        f.renew_for(Duration::from_millis(200));
        let keyed = f.writes.try_iter().any(|w| w.0 == crate::KEY_ON);
        assert!(
            keyed && f.tx.status.lock().reason.is_none(),
            "a tune keys, the trip acknowledged by it: {:?}",
            f.tx.status.lock().reason
        );
        f.tx.cmd.send(TxCmd::Tune(false)).unwrap();
        until(&f, "tune off", |s| !s.ptt);
        amp(crate::amp::State::Operate, 0.0, 0.0);
        std::thread::sleep(Duration::from_millis(200));
        // In standby (bypassed) a reading of the radio's own power passing through is no matter: the amplifier isn't
        // transmitting, so only the radio's bridge counts.
        f.tx.cmd.send(ext(14.074e6, 15)).unwrap();
        until(&f, "keyed again", |s| s.ptt);
        let t2 = Instant::now();
        while t2.elapsed() < Duration::from_millis(500) {
            amp(crate::amp::State::Standby, 5.0, 4.0);
            ext_feed(&f, 1_000.0, 0.5, 0.05, &mut phase);
        }
        let st = f.tx.status.lock().clone();
        assert!(st.ptt && st.backoff_db > -0.5, "{st:?}");
        f.tx.cmd.send(TxCmd::ExtKey(None)).unwrap();
    }

    /// The writes queued so far: 0x34 with the gated "on" as written, and the drive (0x09).
    fn writes_now(f: &Fake) -> Vec<Write> {
        f.writes
            .try_iter()
            .filter_map(|w| match w.0 {
                0x34 | 0x09 => Some(w),
                crate::KEY_ON => Some((0x34, f.gate.on.load(Ordering::SeqCst))),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_tune_bypasses_the_amplifier_as_set() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        let status = || f.tx.status.lock().clone();
        let amp = |state: crate::amp::State| {
            let st = crate::amp::Status {
                link: crate::amp::Link::Up,
                model: "ACOM 700S".into(),
                state,
                band: 1 << 5,
                ..Default::default()
            };
            *f.amp.lock() = st.now(Instant::now(), true);
        };
        let keyed_on = |w: &[Write]| w.iter().filter(|w| w.0 == 0x34 && w.1 & 1 != 0).copied().collect::<Vec<_>>();
        let config = |amp_tune: AmpTune, amp_fitted: bool| {
            f.tx.cmd.send(TxCmd::Config(TxConfig { amp_tune, amp_fitted, ..TxConfig::default() })).unwrap()
        };
        f.tx.cmd.send(TxCmd::Spec(TxSpec { freq_hz: 14.2e6, drive4: 8, tune_db: -6.0, ..TxSpec::default() })).unwrap();

        // An amplifier fitted, in standby already: the tune at once, its key held off, at the radio's full drive
        // and amplitude; the drive and the key as set again after.
        config(AmpTune::Bypass, true);
        amp(crate::amp::State::Standby);
        std::thread::sleep(Duration::from_millis(100));
        while f.writes.try_recv().is_ok() {}
        let (_, st) = generic_tune(&f, |_| 1.2);
        assert!(st.atu.starts_with("tuned") && !st.amp_bypass, "{st:?}");
        let w = writes_now(&f);
        let on = keyed_on(&w);
        assert!(
            !on.is_empty() && on.iter().all(|w| w.1 & 1 << 6 != 0 && w.1 & 1 << 4 != 0),
            "keyed with the PTT output off: {w:x?}"
        );
        assert!(on.iter().all(|w| w.1 >> 16 > 60_000), "the full amplitude: {on:x?}");
        let drives: Vec<u32> = w.iter().filter(|w| w.0 == 0x09).map(|w| w.1 >> 28).collect();
        assert!(drives.first() == Some(&15) && drives.last() == Some(&8), "full drive, then as set: {drives:?}");

        // At the tune level: the key still held off, the amplitude the tune level's (-6 dB of the drive's).
        config(AmpTune::BypassLevel, true);
        std::thread::sleep(Duration::from_millis(100));
        while f.writes.try_recv().is_ok() {}
        let (_, st) = generic_tune(&f, |_| 1.2);
        assert!(st.atu.starts_with("tuned"), "{st:?}");
        let on = keyed_on(&writes_now(&f));
        assert!(
            !on.is_empty() && on.iter().all(|w| w.1 & 1 << 6 != 0 && (30_000..36_000).contains(&(w.1 >> 16))),
            "{on:x?}"
        );

        // In operate: the tune waits for its standby (the link asked for it), then goes.
        config(AmpTune::Bypass, true);
        amp(crate::amp::State::Operate);
        std::thread::sleep(Duration::from_millis(100));
        f.tx.cmd.send(TxCmd::Atu(true)).unwrap();
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(400) {
            amp(crate::amp::State::Operate);
            let _ = f.tx.cmd.send(TxCmd::Renew);
            std::thread::sleep(Duration::from_millis(50));
        }
        let st = status();
        assert!(st.atu_busy && st.amp_bypass && !st.tune && st.atu == "putting the amplifier in standby", "{st:?}");
        amp(crate::amp::State::Standby);
        *f.tune.lock() = Some((Instant::now(), |_| 1.2));
        let t1 = Instant::now();
        while !status().tune && t1.elapsed() < Duration::from_secs(1) {
            let _ = f.tx.cmd.send(TxCmd::Renew);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(status().tune && status().atu == "tuning", "{:?}", status());
        f.tx.cmd.send(TxCmd::Atu(false)).unwrap();
        *f.tune.lock() = None;
        std::thread::sleep(Duration::from_millis(250));
        assert!(!status().amp_bypass && !status().tune);

        // In operate but with no standby over its link: bypassed by its key alone, the tune at once.
        let no_standby = || {
            let st = crate::amp::Status {
                link: crate::amp::Link::Up,
                model: "ACOM 700S".into(),
                state: crate::amp::State::Operate,
                band: 1 << 5,
                ..Default::default()
            };
            *f.amp.lock() = st.now(Instant::now(), true).map(|n| crate::amp::AmpNow { standby: false, ..n });
        };
        no_standby();
        std::thread::sleep(Duration::from_millis(100));
        while f.writes.try_recv().is_ok() {}
        f.tx.cmd.send(TxCmd::Atu(true)).unwrap();
        *f.tune.lock() = Some((Instant::now(), |_| 1.2));
        let t3 = Instant::now();
        while !status().tune && t3.elapsed() < Duration::from_secs(1) {
            no_standby();
            let _ = f.tx.cmd.send(TxCmd::Renew);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(status().tune && t3.elapsed() < Duration::from_millis(500), "{:?}", status());
        f.tx.cmd.send(TxCmd::Atu(false)).unwrap();
        *f.tune.lock() = None;
        std::thread::sleep(Duration::from_millis(250));
        let on = keyed_on(&writes_now(&f));
        assert!(!on.is_empty() && on.iter().all(|w| w.1 & 1 << 6 != 0), "its key held off: {on:x?}");

        // The key follows transmit again only 200 ms after the carrier stops.
        config(AmpTune::Bypass, true);
        amp(crate::amp::State::Standby);
        std::thread::sleep(Duration::from_millis(100));
        while f.writes.try_recv().is_ok() {}
        f.tx.cmd.send(TxCmd::Atu(true)).unwrap();
        *f.tune.lock() = Some((Instant::now(), |_| 1.2));
        f.renew_for(Duration::from_millis(300));
        let w = writes_now(&f);
        assert!(keyed_on(&w).iter().all(|w| w.1 & 1 << 6 != 0), "{w:x?}");
        f.tx.cmd.send(TxCmd::Atu(false)).unwrap();
        let off = Instant::now();
        let mut freed = None;
        while off.elapsed() < Duration::from_millis(600) {
            for w in writes_now(&f) {
                if w.0 == 0x34 && w.1 & 1 << 6 == 0 && freed.is_none() {
                    freed = Some(off.elapsed());
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        *f.tune.lock() = None;
        let freed = freed.expect("the PTT output let go of");
        assert!((Duration::from_millis(190)..Duration::from_millis(400)).contains(&freed), "{freed:?}");
        assert!(!status().amp_bypass);

        // The interlock: in standby its meter reading the radio's power is no matter; transmitting stops the tune.
        let amp_w = |state: crate::amp::State, fwd_w: f32| {
            let st = crate::amp::Status {
                link: crate::amp::Link::Up,
                model: "ACOM 700S".into(),
                state,
                band: 1 << 5,
                fwd_w,
                ..Default::default()
            };
            *f.amp.lock() = st.now(Instant::now(), true);
        };
        f.tx.cmd.send(TxCmd::Atu(true)).unwrap();
        *f.tune.lock() = Some((Instant::now(), |_| 2.0));
        let t4 = Instant::now();
        while t4.elapsed() < Duration::from_millis(500) {
            amp_w(crate::amp::State::Standby, 5.0);
            let _ = f.tx.cmd.send(TxCmd::Renew);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(status().tune && status().atu_busy, "{:?}", status());
        let t5 = Instant::now();
        while status().atu_busy && t5.elapsed() < Duration::from_secs(1) {
            amp_w(crate::amp::State::Transmitting, 150.0);
            std::thread::sleep(Duration::from_millis(10));
        }
        let st = status();
        assert!(
            !st.tune
                && st.atu_failed
                && st.atu.contains("transmitted while it should have been bypassed")
                && t5.elapsed() < Duration::from_millis(200),
            "{st:?}"
        );
        *f.tune.lock() = None;
        std::thread::sleep(Duration::from_millis(300));

        // One that stays in operate: given up, no carrier.
        while f.writes.try_recv().is_ok() {}
        f.tx.cmd.send(TxCmd::Atu(true)).unwrap();
        let t2 = Instant::now();
        while status().atu_busy || t2.elapsed() < Duration::from_millis(100) {
            assert!(t2.elapsed() < Duration::from_secs(5), "{:?}", status());
            amp(crate::amp::State::Operate);
            let _ = f.tx.cmd.send(TxCmd::Renew);
            std::thread::sleep(Duration::from_millis(50));
        }
        let took = t2.elapsed().as_secs_f32();
        std::thread::sleep(Duration::from_millis(300));
        let st = status();
        assert!(st.atu == "the amplifier didn't go to standby: not tuned" && st.atu_failed && !st.amp_bypass, "{st:?}");
        assert!((2.9..3.8).contains(&took), "{took}");
        assert!(keyed_on(&writes_now(&f)).is_empty(), "never keyed");

        // Through it: as any transmission, the key following; and with no amplifier fitted, whatever the setting.
        for (tune, fitted) in [(AmpTune::Through, true), (AmpTune::Bypass, false)] {
            config(tune, fitted);
            *f.amp.lock() = None;
            std::thread::sleep(Duration::from_millis(100));
            while f.writes.try_recv().is_ok() {}
            let (_, st) = generic_tune(&f, |_| 1.2);
            assert!(st.atu.starts_with("tuned") && !st.amp_bypass, "{tune:?} {fitted}: {st:?}");
            let on = keyed_on(&writes_now(&f));
            assert!(
                !on.is_empty() && on.iter().all(|w| w.1 & 1 << 6 == 0 && (30_000..36_000).contains(&(w.1 >> 16))),
                "{tune:?} {fitted}: {on:x?}"
            );
        }
    }

    #[test]
    fn an_acom_in_line_on_another_band_holds_transmitting() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        f.tx.cmd.send(TxCmd::Spec(TxSpec { freq_hz: 7.074e6, drive_db: 0.0, drive4: 8, ..TxSpec::default() })).unwrap();
        let set = |state: crate::amp::State, guard: bool| {
            let st = crate::amp::Status {
                link: crate::amp::Link::Up,
                model: "ACOM 700S".into(),
                state,
                band: 1 << 5,
                ..Default::default()
            };
            *f.amp.lock() = st.now(Instant::now(), guard);
        };
        // In operate on 20m: 40m waits (the status says why), 20m goes.
        set(crate::amp::State::Operate, true);
        until(&f, "refused", |s| s.refused.as_deref().unwrap_or("").contains("is on 20 m, not 40 m"));
        f.tx.cmd.send(ext(7.074e6, 8)).unwrap();
        until(&f, "not keyed on 40m", |s| s.reason.as_deref().unwrap_or("").contains("is on 20 m"));
        assert!(!f.tx.status.lock().ptt);
        f.tx.cmd.send(ext(14.074e6, 8)).unwrap();
        until(&f, "keyed on 20m", |s| s.ptt);
        f.tx.cmd.send(TxCmd::ExtKey(None)).unwrap();
        until(&f, "unkeyed", |s| !s.ptt);
        // In standby (bypassed), or the guard off: anywhere.
        for (state, guard) in [(crate::amp::State::Standby, true), (crate::amp::State::Operate, false)] {
            set(state, guard);
            until(&f, "not refused", |s| s.refused.is_none());
            std::thread::sleep(Duration::from_millis(150));
            f.tx.cmd.send(ext(7.074e6, 8)).unwrap();
            until(&f, "keyed on 40m", |s| s.ptt);
            f.tx.cmd.send(TxCmd::ExtKey(None)).unwrap();
            until(&f, "unkeyed", |s| !s.ptt);
        }
    }

    #[test]
    fn so2r_one_transmitter_at_a_time_and_only_with_the_focus() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        f.tx.cmd
            .send(TxCmd::Spec(TxSpec { freq_hz: 14.074e6, drive_db: 0.0, drive4: 8, ..TxSpec::default() }))
            .unwrap();
        // (this radio is radio 1; radio 2's seat stands in for the other session's engine)
        let board = crate::so2r::board();
        let other = crate::so2r::Seat::default();
        other.set(2);
        f.tx.so2r.set(1);
        board.set_on(true);
        board.set_focus(2).unwrap();
        until(&f, "refused", |s| s.refused.as_deref().unwrap_or("").contains("radio 2 has the TX focus"));
        for c in [TxCmd::Ptt(true), TxCmd::Tune(true), ext(14.074e6, 8)] {
            f.tx.cmd.send(c).unwrap();
            std::thread::sleep(Duration::from_millis(60));
            let st = f.tx.status.lock().clone();
            assert!(!st.ptt && !st.tune && st.reason.as_deref().unwrap_or("").contains("TX1"), "{st:?}");
            let _ = f.tx.cmd.send(TxCmd::Ptt(false));
            let _ = f.tx.cmd.send(TxCmd::ExtKey(None));
        }
        assert!(!writes_now(&f).iter().any(|w| w.0 == 0x34 && w.1 & 1 != 0), "never keyed");
        // the focus here: it keys, holding the transmitter; the focus can't move meanwhile
        board.set_focus(1).unwrap();
        until(&f, "not refused", |s| s.refused.is_none());
        f.tx.cmd.send(ext(14.074e6, 8)).unwrap();
        until(&f, "keyed", |s| s.ptt);
        assert_eq!(board.get().claim, 1);
        assert_eq!(board.set_focus(2).unwrap_err(), "not while radio 1 is transmitting");
        assert!(other.claim().unwrap().contains("radio 1 is transmitting"), "the other radio refused");
        f.tx.cmd.send(TxCmd::ExtKey(None)).unwrap();
        until(&f, "unkeyed", |s| !s.ptt);
        let t0 = Instant::now();
        while board.get().claim != 0 {
            assert!(t0.elapsed() < Duration::from_secs(2), "{:?}", board.get());
            std::thread::sleep(Duration::from_millis(5));
        }
        // the other radio transmitting (with the focus): refused here, and not keyed after it stops either
        board.set_focus(2).unwrap();
        assert_eq!(other.claim(), None);
        f.tx.cmd.send(ext(14.074e6, 8)).unwrap();
        until(&f, "refused while the other transmits", |s| {
            s.reason.as_deref().unwrap_or("").contains("radio 2 is transmitting")
        });
        other.release();
        board.set_focus(1).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert!(!f.tx.status.lock().ptt, "nothing keys by itself");
        board.set_on(false);
        f.tx.so2r.set(0);
    }

    #[test]
    fn a_programs_transmission_with_a_fake_radio() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        let mut ph = 0f32;
        let session = TxSpec { freq_hz: 14.2e6, drive_db: 0.0, drive4: 8, ..TxSpec::default() };
        f.tx.cmd.send(TxCmd::Spec(session.clone())).unwrap();

        // Keyed at the program's carrier, its drive capped by the session's, its name in the status; its I/Q sent as
        // the radio takes it (scaled by the drive: 0 dB here, so magnitude 0.5 is half of full scale; conjugated as
        // the chain's output is: a tone above the carrier turns the other way on the wire, and goes out above it);
        // ended by the program with the last flag and a fade.
        f.tx.cmd.send(ext(14.074e6, 12)).unwrap();
        until(&f, "keyed for the program", |s| s.ptt && s.ext == "prog");
        {
            let s = f.tx.status.lock();
            let on = s.on_air.as_ref().unwrap();
            assert_eq!((on.freq_hz, on.drive4), (14.074e6, 8), "the session's drive caps the program's");
        }
        let first = f.dgrams.lock().len();
        ext_feed(&f, 1_000.0, 0.5, 0.6, &mut ph);
        f.tx.cmd.send(TxCmd::ExtKey(None)).unwrap();
        until(&f, "let go", |s| !s.ptt && s.ext.is_empty());
        std::thread::sleep(Duration::from_millis(100));
        {
            let g = f.dgrams.lock();
            let burst: Vec<&Dgram> = g[first..].iter().filter(|d| d.format == proto::hlt1::FORMAT_IQ).collect();
            let last = burst.last().unwrap();
            assert!(last.flags & proto::hlt1::LAST != 0 && last.flags & proto::hlt1::ABORT == 0);
            let iq: Vec<Complex32> =
                burst.iter().flat_map(|d| d.iq.iter()).map(|&(i, q)| Complex32::new(i as f32, q as f32)).collect();
            let loud: Vec<Complex32> = iq.iter().copied().filter(|z| z.norm() > 1_000.0).collect();
            assert!(loud.len() > 20_000, "{} loud samples of {}", loud.len(), iq.len());
            let mid = &loud[loud.len() / 4..loud.len() * 3 / 4];
            for z in mid {
                assert!((z.norm() - 16_384.0).abs() < 200.0, "{z}: not half of full scale");
            }
            let turn: f32 = mid.windows(2).map(|w| (w[1] * w[0].conj()).arg()).sum::<f32>() / (mid.len() - 1) as f32;
            let hz = turn * 48_000.0 / (2.0 * std::f32::consts::PI);
            assert!(
                (hz + 1_000.0).abs() < 5.0,
                "{hz} Hz on the wire: a program's +1 kHz must be −1 kHz there (the radio's orientation)"
            );
            // (faded to nothing, not cut: the last samples small, the 5 ms before them falling smoothly from the
            // tone's level, still turning as it did)
            let live: Vec<Complex32> = iq.iter().copied().filter(|z| z.norm() > 0.0).collect();
            let end = live.last().unwrap();
            assert!(end.norm() < 2_000.0, "ends at {end}: cut, not faded");
            let tail = &live[live.len() - dsp::tx::RAMP..];
            assert!(tail[0].norm() > 15_000.0, "the fade starts at {}", tail[0].norm());
            assert!(
                tail.windows(2).all(|w| w[1].norm() <= w[0].norm() + 50.0 && (w[1] - w[0]).norm() < 2_500.0),
                "a step in the fade"
            );
        }
        // The session's spec back: its own PTT keys at its own frequency.
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        until(&f, "the operator keyed", |s| s.ptt);
        assert_eq!(f.tx.status.lock().on_air.as_ref().unwrap().freq_hz, 14.2e6);
        f.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
        until(&f, "the operator let go", |s| !s.ptt);
        std::thread::sleep(Duration::from_millis(200));

        // Over full scale from the program: limited to full scale (never wrapped or clipped per axis).
        f.tx.cmd.send(ext(14.074e6, 15)).unwrap();
        until(&f, "keyed", |s| s.ptt);
        let first = f.dgrams.lock().len();
        ext_feed(&f, 700.0, 3.0, 0.4, &mut ph);
        f.tx.cmd.send(TxCmd::ExtKey(None)).unwrap();
        until(&f, "let go", |s| !s.ptt);
        {
            let g = f.dgrams.lock();
            let peak = g[first..].iter().map(|d| d.peak).fold(0.0, f32::max);
            assert!(peak <= 32_767.0 * 1.001 && peak > 32_000.0, "{peak}");
        }
        std::thread::sleep(Duration::from_millis(200));

        // The page's PTT going off (and CAT's, TCI's, VOX's) is the operator's over ending, not the program's: it
        // stays on. CAT, TCI and VOX can't take it either.
        f.tx.cmd.send(ext(14.074e6, 15)).unwrap();
        until(&f, "keyed", |s| s.ptt);
        f.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
        f.tx.cmd.send(TxCmd::PttAuto(false)).unwrap();
        f.tx.cmd.send(TxCmd::PttAuto(true)).unwrap();
        ext_feed(&f, 1_000.0, 0.5, 0.3, &mut ph);
        {
            let s = f.tx.status.lock();
            assert!(s.ptt && s.ext == "prog", "{:?}", s.reason);
            assert!(s.reason.as_deref().unwrap_or("").contains("PTT refused"), "{:?}", s.reason);
        }
        // The operator's PTT stops it (and doesn't key: pressed again, it does).
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        until(&f, "stopped by the operator", |s| !s.ptt && s.ext.is_empty());
        std::thread::sleep(Duration::from_millis(200));
        assert!(!f.tx.status.lock().ptt);
        // (the program's I/Q after that goes nowhere, and a new carrier or drive from it doesn't key it again)
        let n = f.dgrams.lock().len();
        f.tx.cmd
            .send(TxCmd::ExtSet(ExtSpec { freq_hz: 14.075e6, drive4: 9, mode: "HPSDR".into(), label: "prog".into() }))
            .unwrap();
        ext_feed(&f, 1_000.0, 0.5, 0.2, &mut ph);
        assert_eq!(f.dgrams.lock().len(), n, "sent after the operator stopped it");
        assert!(!f.tx.status.lock().ptt);

        // The program can't take the transmitter from the operator, nor from a data transmission.
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        until(&f, "the operator keyed", |s| s.ptt);
        f.tx.cmd.send(ext(14.074e6, 15)).unwrap();
        until(&f, "refused", |s| s.reason.as_deref().unwrap_or("").contains("program's transmission refused"));
        assert!(f.tx.status.lock().ext.is_empty());
        f.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
        until(&f, "the operator let go", |s| !s.ptt);
        std::thread::sleep(Duration::from_millis(200));
        let mut ev = events(&f);
        f.tx.cmd.send(TxCmd::Data(data_req(7, tone(1.0), Instant::now() + Duration::from_secs(5)))).unwrap();
        wait_for(&mut ev, 7, DataState::Queued, 1.0);
        f.tx.cmd.send(ext(14.074e6, 15)).unwrap();
        until(&f, "refused for the data", |s| s.reason.as_deref().unwrap_or("").contains("data transmission"));
        assert!(!f.tx.status.lock().ptt);
        f.tx.cmd.send(TxCmd::DataCancel { id: 7, now: true }).unwrap();
        wait_for(&mut ev, 7, DataState::Cancelled, 1.0);

        // Outside the bands: refused (its carrier, and a signal either side of it); moving out of them on the air:
        // ended.
        f.tx.cmd.send(ext(15.0e6, 15)).unwrap();
        until(&f, "refused out of band", |s| s.reason.as_deref().unwrap_or("").contains("outside the bands"));
        assert!(!f.tx.status.lock().ptt);
        f.tx.cmd.send(ext(14.349e6, 15)).unwrap();
        until(&f, "refused at the edge", |s| s.reason.as_deref().unwrap_or("").contains("14.3520"));
        f.tx.cmd.send(ext(14.074e6, 15)).unwrap();
        until(&f, "keyed", |s| s.ptt);
        ext_feed(&f, 1_000.0, 0.5, 0.2, &mut ph);
        f.tx.cmd
            .send(TxCmd::ExtSet(ExtSpec { freq_hz: 14.1e6, drive4: 4, mode: "HPSDR".into(), label: "prog".into() }))
            .unwrap();
        ext_feed(&f, 1_000.0, 0.5, 0.1, &mut ph);
        assert_eq!(f.tx.status.lock().on_air.as_ref().map(|o| o.freq_hz), Some(14.074e6), "on_air is the over's start");
        f.tx.cmd
            .send(TxCmd::ExtSet(ExtSpec { freq_hz: 15.0e6, drive4: 4, mode: "HPSDR".into(), label: "prog".into() }))
            .unwrap();
        until(&f, "ended out of band", |s| !s.ptt && s.ext.is_empty());

        // The lease: a program whose I/Q stops is cut; and its I/Q never renews anyone else's over (the operator's
        // PTT with no renewals of its own is cut, however much I/Q a program sends meanwhile).
        std::thread::sleep(Duration::from_millis(200));
        f.tx.cmd.send(ext(14.074e6, 15)).unwrap();
        until(&f, "keyed", |s| s.ptt);
        let t0 = Instant::now();
        until(&f, "cut", |s| !s.ptt);
        assert!(t0.elapsed() >= LEASE - Duration::from_millis(50), "{:?}", t0.elapsed());
        assert!(f.tx.status.lock().ext.is_empty());
        std::thread::sleep(Duration::from_millis(200));
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        until(&f, "the operator keyed", |s| s.ptt);
        let t0 = Instant::now();
        ext_feed(&f, 1_000.0, 0.5, 1.2, &mut ph);
        assert!(!f.tx.status.lock().ptt, "the program's I/Q kept the operator's over on the air");
        assert!(t0.elapsed() >= LEASE);

        // The session's settings changed during a program's over: kept for after it, the program's carrier kept on
        // the air.
        std::thread::sleep(Duration::from_millis(200));
        f.tx.cmd.send(ext(14.074e6, 15)).unwrap();
        until(&f, "keyed", |s| s.ptt);
        f.tx.cmd.send(TxCmd::Spec(TxSpec { freq_hz: 14.25e6, ..session.clone() })).unwrap();
        ext_feed(&f, 1_000.0, 0.5, 0.2, &mut ph);
        f.tx.cmd.send(TxCmd::ExtKey(None)).unwrap();
        until(&f, "let go", |s| !s.ptt);
        std::thread::sleep(Duration::from_millis(200));
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        until(&f, "the operator keyed", |s| s.ptt);
        assert_eq!(f.tx.status.lock().on_air.as_ref().unwrap().freq_hz, 14.25e6);
        f.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
        until(&f, "the operator let go", |s| !s.ptt);

        // The session in CW: the program still sends its I/Q (I/Q datagrams, not key bits), and the session's CW is
        // back after (its key sends CW again).
        std::thread::sleep(Duration::from_millis(200));
        f.tx.cmd.send(TxCmd::Spec(TxSpec { freq_hz: 14.03e6, ..cw_spec() })).unwrap();
        f.tx.cmd.send(ext(14.074e6, 15)).unwrap();
        until(&f, "keyed in spite of CW", |s| s.ptt && s.ext == "prog");
        let first = f.dgrams.lock().len();
        ext_feed(&f, 1_000.0, 0.5, 0.2, &mut ph);
        f.tx.cmd.send(TxCmd::ExtKey(None)).unwrap();
        until(&f, "let go", |s| !s.ptt);
        assert!(f.dgrams.lock()[first..].iter().all(|d| d.format == proto::hlt1::FORMAT_IQ));
        std::thread::sleep(Duration::from_millis(200));
        f.tx.cmd.send(TxCmd::CwText("E".into(), 0.0)).unwrap();
        f.renew_for(Duration::from_millis(900));
        assert_eq!(f.dgrams.lock().last().unwrap().format, proto::hlt1::FORMAT_CW, "the session's CW not back");
        let _ = f.tx.cmd.send(TxCmd::Stop);
    }

    /// A sweep's events until it ends (the lease renewed meanwhile, unless told not to); what it measured and how it
    /// ended.
    fn swept(
        f: &Fake,
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<sweep::Event>,
        renew: bool,
        mut each: impl FnMut(usize),
    ) -> (Vec<sweep::Point>, sweep::How) {
        let end = Instant::now() + Duration::from_secs(12);
        let mut pts = Vec::new();
        loop {
            if renew {
                let _ = f.tx.cmd.send(TxCmd::Renew);
            }
            while let Ok(e) = rx.try_recv() {
                match e {
                    sweep::Event::Point { point, .. } => {
                        pts.push(point);
                        each(pts.len());
                    }
                    sweep::Event::Ended { how, .. } => return (pts, how),
                }
            }
            assert!(Instant::now() < end, "no end: {} points, {:?}", pts.len(), f.tx.status.lock().reason);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn an_swr_sweep_with_a_fake_radio() {
        let _ports = FAKE_PORTS.lock();
        let (data, _cmd) = fake_ports();
        let f = fake(data);
        let (etx, mut ev) = tokio::sync::mpsc::unbounded_channel();
        f.tx.sweeps.lock().push(etx);
        // (the receive filters worked out, so the sweep's hold and release of them shows)
        let cfg = TxConfig {
            filter_board: FilterBoard::N2adr,
            oc: OcConfig { rx_filter: oc::RxFilter::Auto, ..Default::default() },
            ..TxConfig::default()
        };
        let session = TxSpec { freq_hz: 14.2e6, drive_db: 0.0, drive4: 12, ptt_out: true, ..TxSpec::default() };
        f.tx.cmd.send(TxCmd::Config(cfg.clone())).unwrap();
        f.tx.cmd.send(TxCmd::Spec(session.clone())).unwrap();
        std::thread::sleep(Duration::from_millis(150));
        let freqs = sweep::plan(&cfg, "40m", 9).unwrap();
        let req = |freqs: &[f64]| TxCmd::Sweep(sweep::Req { id: 5, band: "40m".into(), freqs: freqs.to_vec() });
        let last = |w: &[Write], a: u8| w.iter().rev().find(|x| x.0 == a).map(|x| x.1);

        // A 1.5:1 antenna, then one at 10:1, then nothing connected: all of the band measured each time, whatever
        // the SWR, and the same power sent.
        for swr in [1.5f32, 10.0, 500.0] {
            f.writes.try_iter().count();
            *f.load.lock() = Some((0.45, swr));
            let first = f.dgrams.lock().len();
            f.tx.cmd.send(req(&freqs)).unwrap();
            let (pts, how) = swept(&f, &mut ev, true, |_| {});
            assert_eq!(how, sweep::How::Done);
            assert_eq!(pts.iter().map(|p| p.freq_hz).collect::<Vec<_>>(), freqs);
            for p in &pts {
                let got = p.swr.unwrap();
                assert!(if swr > 100.0 { got > 50.0 } else { (got / swr - 1.0).abs() < 0.12 }, "{swr}: {p:?}");
                assert!((0.045..0.09).contains(&p.fwd_w), "{p:?}");
                assert_eq!(p.zero_raw, 2.0);
            }
            let w: Vec<Write> = f.writes.try_iter().collect();
            // What the radio was set to before the key: the 40 m low-pass, its lowest drive with the PA on, its
            // reflected-power trip at a quarter of a watt and a key-down limit of seconds; the amplifier's key held off
            // for all of it.
            let key = w.iter().position(|x| x.0 == crate::KEY_ON).expect("keyed");
            let before = &w[..key];
            assert_eq!(last(before, 0x35).unwrap() & 0x7f, 0x04);
            assert_eq!(last(before, 0x09).unwrap(), proto::tx_drive(0, true).1);
            let lim = last(before, 0x36).unwrap();
            assert_eq!((lim >> 16 & 0xfff) as u16, power::raw_for_watts(0.25));
            assert!((lim >> 8 & 0xff) <= 5, "{} s", lim >> 8 & 0xff);
            assert!(f.gate.on.load(Ordering::SeqCst) >> 6 & 1 == 1, "the amplifier keyed");
            assert_eq!(last(before, 0x33).unwrap(), proto::phase_inc(freqs[0], 0.0));
            // While it's on the air: only the frequency changes.
            let off = w.iter().rposition(|x| x.0 == 0x33 && x.1 == proto::phase_inc(freqs[8], 0.0)).unwrap();
            assert!(w[key + 1..=off].iter().all(|x| x.0 == 0x33), "{:x?}", &w[key + 1..=off]);
            // The session's own back after it: its filter, drive and limits.
            let after = &w[off..];
            assert_eq!(last(after, 0x35).unwrap() & 0x7f, 0x08);
            assert_eq!(last(after, 0x09).unwrap(), proto::tx_drive(12, true).1);
            assert_eq!((last(after, 0x36).unwrap() >> 16 & 0xfff) as u16, power::raw_for_watts(cfg.max_reflected_w));
            assert!(!f.tx.status.lock().sweep && !f.tx.status.lock().ptt);
            // One burst: silence, one steady carrier stepped up in level, and a fade; never near full scale.
            let g = f.dgrams.lock();
            let iq: Vec<f32> =
                g[first..].iter().flat_map(|d| d.iq.iter()).map(|&(i, q)| (i as f32).hypot(q as f32)).collect();
            assert!(g[first..].iter().all(|d| d.burst == g[first].burst && d.flags & proto::hlt1::ABORT == 0));
            assert!(iq[..SWEEP_SILENCE].iter().all(|v| *v == 0.0) && iq[SWEEP_SILENCE + 300] > 1_000.0);
            assert!(iq.iter().all(|v| *v < 32_767.0 * 0.6), "{}", iq.iter().copied().fold(0.0, f32::max));
            assert!(*iq.last().unwrap() < 400.0);
        }

        // Far more power than it asked for (its level lost, say): cut, and held until acknowledged.
        *f.load.lock() = Some((0.45, 1.2));
        f.tx.cmd.send(req(&freqs)).unwrap();
        let (pts, how) = swept(&f, &mut ev, true, |n| {
            if n == 2 {
                *f.load.lock() = Some((5.0, 1.2));
            }
        });
        assert!(pts.len() <= 3 && matches!(&how, sweep::How::Stopped(r) if r.contains("far more")), "{how:?}");
        assert!(f.dgrams.lock().last().unwrap().flags & proto::hlt1::ABORT != 0);
        *f.load.lock() = Some((0.45, 1.2));
        f.tx.cmd.send(req(&freqs)).unwrap();
        assert!(matches!(swept(&f, &mut ev, true, |_| {}), (_, sweep::How::Stopped(r)) if r.contains("acknowledge")));
        f.tx.cmd.send(TxCmd::Clear).unwrap();

        // The page gone (no renewals): cut by the lease.
        let t0 = Instant::now();
        f.tx.cmd.send(req(&freqs)).unwrap();
        let (pts, how) = swept(&f, &mut ev, false, |_| {});
        assert!(
            pts.len() < freqs.len() && matches!(&how, sweep::How::Stopped(r) if r.contains("connection lost")),
            "{how:?}"
        );
        assert!(t0.elapsed() < Duration::from_millis(1_300));

        // The radio silent, and the radio's own trip: cut.
        f.tx.cmd.send(req(&freqs)).unwrap();
        let (_, how) = swept(&f, &mut ev, true, |n| {
            if n == 1 {
                f.answering.store(false, Ordering::SeqCst)
            }
        });
        f.answering.store(true, Ordering::SeqCst);
        assert!(matches!(&how, sweep::How::Stopped(r) if r.contains("no status")), "{how:?}");
        f.tx.cmd.send(req(&freqs)).unwrap();
        let (_, how) = swept(&f, &mut ev, true, |n| {
            if n == 1 {
                f.faults.store(1 << 7, Ordering::SeqCst)
            }
        });
        f.faults.store(0, Ordering::SeqCst);
        assert!(matches!(&how, sweep::How::Stopped(r) if r.contains("radio:")), "{how:?}");

        // The operator's PTT stops it, and doesn't key; a program's is refused; the Stop button stops it.
        for (c, said) in [(TxCmd::Ptt(true), "operator"), (TxCmd::SweepStop, "stopped"), (TxCmd::Ptt(false), "stopped")]
        {
            let mut c = Some(c);
            f.tx.cmd.send(req(&freqs)).unwrap();
            let (pts, how) = swept(&f, &mut ev, true, |n| {
                if n == 1 {
                    f.tx.cmd.send(TxCmd::PttAuto(true)).unwrap();
                } else if n == 3
                    && let Some(c) = c.take()
                {
                    f.tx.cmd.send(c).unwrap();
                }
            });
            assert!(
                (3..=4).contains(&pts.len()) && matches!(&how, sweep::How::Stopped(r) if r.contains(said)),
                "{}: {how:?}",
                pts.len()
            );
            assert!(!f.tx.status.lock().ptt);
            let g = f.dgrams.lock();
            assert!(g.last().unwrap().flags & proto::hlt1::LAST != 0, "cut, not faded");
        }

        // Stopped before it keyed: never keyed.
        let n = f.dgrams.lock().len();
        f.tx.cmd.send(req(&freqs)).unwrap();
        f.tx.cmd.send(TxCmd::SweepStop).unwrap();
        assert!(matches!(swept(&f, &mut ev, true, |_| {}), (p, sweep::How::Stopped(_)) if p.is_empty()));
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(f.dgrams.lock().len(), n);

        // No power comes out: this band can't be, and it says what to look at.
        *f.load.lock() = Some((0.002, 1.0));
        f.tx.cmd.send(req(&freqs)).unwrap();
        assert!(
            matches!(swept(&f, &mut ev, true, |_| {}), (p, sweep::How::Band(r)) if p.is_empty() && r.contains("filter board"))
        );
        *f.load.lock() = Some((0.45, 1.2));

        // Refused: out of the bands (any one of its frequencies), two bands at once, while something has the
        // transmitter or is due, a transverter chosen.
        for (bad, said) in
            [(vec![7.1e6, 7.2e6], "outside the bands"), (vec![7.1e6, 14.1e6], "more than one"), (vec![], "nothing")]
        {
            f.tx.cmd.send(req(&bad)).unwrap();
            let (p, how) = swept(&f, &mut ev, true, |_| {});
            assert!(p.is_empty() && matches!(&how, sweep::How::Stopped(r) if r.contains(said)), "{how:?}");
        }
        f.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
        until(&f, "keyed", |s| s.ptt);
        f.tx.cmd.send(req(&freqs)).unwrap();
        assert!(matches!(swept(&f, &mut ev, true, |_| {}), (_, sweep::How::Stopped(r)) if r.contains("in use")));
        assert!(f.tx.status.lock().ptt, "the operator's over ended");
        f.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
        until(&f, "let go", |s| !s.ptt);
        assert_eq!(f.tx.status.lock().on_air.as_ref().unwrap().freq_hz, 14.2e6, "the session's own frequency");
        std::thread::sleep(Duration::from_millis(150));
        f.tx.cmd.send(TxCmd::Data(data_req(9, tone(0.5), Instant::now() + Duration::from_secs(5)))).unwrap();
        f.tx.cmd.send(req(&freqs)).unwrap();
        assert!(
            matches!(swept(&f, &mut ev, true, |_| {}), (_, sweep::How::Stopped(r)) if r.contains("data transmission"))
        );
        f.tx.cmd.send(TxCmd::DataCancel { id: 9, now: true }).unwrap();
        // (and a data transmission that falls due during a sweep is refused, the sweep going on)
        let mut dev = events(&f);
        f.tx.cmd.send(req(&freqs)).unwrap();
        let (_, how) = swept(&f, &mut ev, true, |n| {
            if n == 1 {
                f.tx.cmd.send(TxCmd::Data(data_req(10, tone(0.5), Instant::now()))).unwrap()
            }
        });
        assert_eq!(how, sweep::How::Done);
        wait_for(&mut dev, 10, DataState::Refused, 1.0);

        // The receive filters: the band's own low-pass and no high-pass while held, a sweep's frequencies never
        // moving them; as they were after.
        f.writes.try_iter().count();
        f.tx.cmd.send(TxCmd::SweepListen(Some(7.1e6))).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(last(&f.writes.try_iter().collect::<Vec<_>>(), 0x00), Some(0x04 << 17));
        f.tx.cmd.send(req(&freqs)).unwrap();
        swept(&f, &mut ev, true, |_| {});
        assert_eq!(last(&f.writes.try_iter().collect::<Vec<_>>(), 0x00), None, "the relays moved during a sweep");
        f.tx.cmd.send(TxCmd::SweepListen(None)).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(last(&f.writes.try_iter().collect::<Vec<_>>(), 0x00), Some(0x48 << 17));
        // (without it, a sweep of another band leaves them where they are)
        f.tx.cmd.send(req(&freqs)).unwrap();
        swept(&f, &mut ev, true, |_| {});
        assert_eq!(last(&f.writes.try_iter().collect::<Vec<_>>(), 0x00), None);

        // Settings changed during one: it stops, and they're in force after.
        f.tx.cmd.send(req(&freqs)).unwrap();
        let (_, how) = swept(&f, &mut ev, true, |n| {
            if n == 1 {
                f.tx.cmd.send(TxCmd::Config(TxConfig { max_power_w: 3.0, ..cfg.clone() })).unwrap()
            }
        });
        assert!(matches!(how, sweep::How::Stopped(r) if r.contains("settings")));
        let _ = f.tx.cmd.send(TxCmd::Stop);
    }
}
