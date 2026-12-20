//! kweb's demodulated audio, as its own web page gets it: a WebSocket to kweb (port 8073, `/ws`) joined as an
//! ordinary listener with one VFO. kweb demodulates (its modes, passband, AGC, noise blanker, squelch) and sends the
//! VFO's audio, 24 kS/s (PCM12: 12 kS/s), and its meter; the waterfall comes on the same connection (as
//! [`crate::KwebWaterfall`]'s), so nothing here needs kbridge's host port.
//!
//! The protocol (kweb/src/main.cpp, kweb/src/codec.hpp, kweb/src/dsp.hpp, kweb/www/index.html):
//! - Joining with audio (no `noaudio` in the query) gives the listener its first VFO, id 0, on kweb's default
//!   source, at that source's centre, USB 50..2700 Hz, kweb's default codec ([kweb] default_codec: Opus on a
//!   multi-core board, ADPCM on a BeagleBone). If the CPU guard refuses it, a note says so ("the CPU is busy: audio
//!   needs ..: waterfalls only for now") and kweb tries again every 4 s ("audio is available now").
//! - `{"t":"tune","f":..,"id":0}`: listen to a frequency. kweb keeps the source if it covers [f + lo, f + hi] (its
//!   middle 80 %), else picks one: a running source that covers it (the narrowest), an idle band, an idle host
//!   slice, the listener's own receiver (made, or moved), and last, for the owner only, the shared free window
//!   moved there. A move is told in a note ("now on 40m"); nothing covering it, "no source covers N kHz now".
//! - `{"t":"vfo","id":0,...}`: the VFO's settings, only what changed (as the page sends each control). A frequency
//!   given here is taken only inside the current source (else a note "VFO A: .. is outside this range": kweb
//!   never changes source for a `vfo`); a mode resets the passband to the mode's default unless lo and hi come in the
//!   same message; a squelch type resets its threshold unless `sql` comes with it. So: **`tune` for the frequency,
//!   `vfo` for the rest** ([`KwebAudio::tune`], [`KwebAudio::set_vfo`]).
//! - Audio frames (binary, type 0x10), 20 ms each: u8 0x10, u8 vfo id, u8 codec (1 IMA ADPCM, 2 Opus, 3 PCM 12 kS/s,
//!   4 Opus HQ), u8 flags (bit0 muted: the VFO outside its source; bit1 stereo; bit2 the time is from GPS; bit3 from
//!   the system clock via the ADC's sample ticks), u32 seq (per VFO, counting frames kweb skipped for a congested
//!   listener too), u32 samples per channel (480; PCM12 240), u32 sec, u32 nsec (UTC of the frame's first sample:
//!   with bit2 or bit3 the sample's own time at the antenna, the FPGA's and kweb's filter delays taken off; with
//!   neither, when it left kweb's demodulator), u8 seconds since the GPS clock snapshot the stamp uses (255: not GPS),
//!   3 zero bytes, then the codec's frame. Little endian. See [`AudioHeader`], [`AudioDecoder`].
//! - Text: `status` (each second, and at once after a change: the VFO as kweb has it, sources, users, the CPU),
//!   `m` (the meter, 5/s: [`Meter`]), `note` ([`Note`]), `zoom`, `full`.
//!
//! Nothing else is ever sent from here: no `source`, `ddc`, `owner`, `along`, `vfo_del` or admin message.

use crate::Error;
use crate::kweb::{KwebStats, Row, Status, View, Zoom, js_number, vis_json, wf_json};
use crate::kweb_conn::{Core, CoreOptions};
use crossbeam_channel::Receiver;
use serde_json::Value;
use std::time::{Duration, Instant};

/// The audio frame's type byte.
pub const AUDIO_TYPE: u8 = 0x10;
/// The audio frame header's length.
pub const AUDIO_HEADER: usize = 24;
/// kweb's audio rate (every codec but PCM12).
pub const AUDIO_RATE: u32 = 24000;
/// PCM12's rate (half-band decimated from 24 kS/s).
pub const PCM12_RATE: u32 = 12000;
/// The VFO this client keeps: the one kweb makes as a listener joins with audio.
pub const VFO_ID: u8 = 0;
/// The vfo id of frames copied to a listener along (never asked for here).
pub const ALONG_ID: u8 = 200;
/// kweb's passband limit: the 24 kS/s output carries +-12 kHz.
pub const MAX_PASSBAND_HZ: f64 = 12000.0;
/// The status's source key for the offer of an own receiver (`kOwnKey`).
pub const OWN_OFFER_KEY: i32 = -100;

/// kweb's tuning limit for a band of `top_hz` (`tune_max`: 33.3 MHz on a KiwiSDR, 62.5 on a FlyDog).
pub fn tune_max_hz(top_hz: f64) -> f64 {
    (top_hz / 1e5).floor() * 1e5
}

/// kweb's modes (dsp.hpp `Mode`, `mode_name`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KwebMode {
    Usb,
    Lsb,
    Cw,
    Am,
    /// AM narrow (+-2.5 kHz).
    Amn,
    /// Synchronous AM (carrier PLL), both sidebands.
    Sam,
    /// SAM, upper sideband.
    Sau,
    /// SAM, lower sideband.
    Sal,
    /// SAM with the sidebands apart: stereo, lower left, upper right.
    Sas,
    Nfm,
    /// The channel's I left and Q right: stereo.
    Iq,
}

impl KwebMode {
    pub const ALL: [KwebMode; 11] = [
        KwebMode::Usb,
        KwebMode::Lsb,
        KwebMode::Cw,
        KwebMode::Am,
        KwebMode::Amn,
        KwebMode::Sam,
        KwebMode::Sau,
        KwebMode::Sal,
        KwebMode::Sas,
        KwebMode::Nfm,
        KwebMode::Iq,
    ];

    /// kweb's name for it, as the protocol has it.
    pub fn name(self) -> &'static str {
        match self {
            KwebMode::Usb => "usb",
            KwebMode::Lsb => "lsb",
            KwebMode::Cw => "cw",
            KwebMode::Am => "am",
            KwebMode::Amn => "amn",
            KwebMode::Sam => "sam",
            KwebMode::Sau => "sau",
            KwebMode::Sal => "sal",
            KwebMode::Sas => "sas",
            KwebMode::Nfm => "nfm",
            KwebMode::Iq => "iq",
        }
    }

    pub fn parse(s: &str) -> Option<KwebMode> {
        KwebMode::ALL.into_iter().find(|m| m.name() == s)
    }

    /// Audio channels (`mode_channels`): SAM L/R and IQ are stereo.
    pub fn channels(self) -> u8 {
        if matches!(self, KwebMode::Sas | KwebMode::Iq) { 2 } else { 1 }
    }

    /// The passband kweb gives the mode when it is set without one (`mode_passband`), Hz from the dial. CW's is
    /// centred on the dial (the signal), heard at the pitch.
    pub fn default_passband(self) -> (f64, f64) {
        match self {
            KwebMode::Usb => (50.0, 2700.0),
            KwebMode::Lsb => (-2700.0, -50.0),
            KwebMode::Cw => (-250.0, 250.0),
            KwebMode::Am | KwebMode::Sam | KwebMode::Sau | KwebMode::Sal | KwebMode::Sas => (-4500.0, 4500.0),
            KwebMode::Amn => (-2500.0, 2500.0),
            KwebMode::Nfm => (-6000.0, 6000.0),
            KwebMode::Iq => (-5000.0, 5000.0),
        }
    }
}

/// The AGC (dsp.hpp `Agc`): slow and fast differ in decay (0.99985 / 0.9995 per sample) and hang (0.5 / 0.1 s).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KwebAgc {
    Slow,
    Fast,
    /// A fixed gain: [`VfoSettings::manual_gain_db`].
    Manual,
}

impl KwebAgc {
    pub fn name(self) -> &'static str {
        match self {
            KwebAgc::Slow => "slow",
            KwebAgc::Fast => "fast",
            KwebAgc::Manual => "manual",
        }
    }
    /// As kweb reads it: anything but "fast" and "manual" is slow.
    pub fn parse(s: &str) -> KwebAgc {
        match s {
            "fast" => KwebAgc::Fast,
            "manual" => KwebAgc::Manual,
            _ => KwebAgc::Slow,
        }
    }
}

/// kweb's audio codecs (main.cpp `Codec`, codec.hpp).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KwebCodec {
    /// IMA ADPCM, 4 bits a sample (96 kbit/s): self-contained 20 ms blocks.
    Adpcm,
    /// Opus (CELT only, restricted low delay), 32 kbit/s a channel (48 for stereo).
    Opus,
    /// int16 at 12 kS/s after kweb's half-band decimator (lossless apart from that: for decoders).
    Pcm12,
    /// Opus at 48 kbit/s a channel (72 for stereo).
    OpusHq,
}

impl KwebCodec {
    pub fn id(self) -> u8 {
        match self {
            KwebCodec::Adpcm => 1,
            KwebCodec::Opus => 2,
            KwebCodec::Pcm12 => 3,
            KwebCodec::OpusHq => 4,
        }
    }
    pub fn from_id(id: u8) -> Option<KwebCodec> {
        Some(match id {
            1 => KwebCodec::Adpcm,
            2 => KwebCodec::Opus,
            3 => KwebCodec::Pcm12,
            4 => KwebCodec::OpusHq,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            KwebCodec::Adpcm => "adpcm",
            KwebCodec::Opus => "opus",
            KwebCodec::Pcm12 => "pcm12",
            KwebCodec::OpusHq => "opus_hq",
        }
    }
    pub fn parse(s: &str) -> Option<KwebCodec> {
        [KwebCodec::Adpcm, KwebCodec::Opus, KwebCodec::Pcm12, KwebCodec::OpusHq].into_iter().find(|c| c.name() == s)
    }
    /// The decoded rate.
    pub fn rate(self) -> u32 {
        if self == KwebCodec::Pcm12 { PCM12_RATE } else { AUDIO_RATE }
    }
    pub fn is_opus(self) -> bool {
        matches!(self, KwebCodec::Opus | KwebCodec::OpusHq)
    }
    /// How much later than the frame's stamp its first decoded sample was at kweb's demodulator output (kweb stamps
    /// the encoder's input): Opus, the encoder's look-ahead (2.5 ms, 60 samples at 24 kS/s); PCM12, the half-band
    /// filter's centre tap less the decimation phase (output k is input sample 2k - 6: 0.25 ms); ADPCM none.
    pub fn delay_s(self) -> f64 {
        match self {
            KwebCodec::Adpcm => 0.0,
            KwebCodec::Opus | KwebCodec::OpusHq => 60.0 / 24000.0,
            KwebCodec::Pcm12 => -6.0 / 24000.0,
        }
    }
}

/// Squelch types (dsp.hpp `SqType`): what is measured, and opens it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SquelchKind {
    Off,
    /// The passband's power before the AGC, dBFS; auto: 6 dB over the passband's noise from N0.
    Level,
    /// NFM: the discriminator's noise above 6 kHz, dB; opens when it falls below the threshold; auto: 8 dB below
    /// the no-carrier noise.
    Noise,
    /// The passband's SNR over the noise floor N0 (the pxx-th percentile of the bins within +-25 kHz), dB.
    Snr,
}

impl SquelchKind {
    pub fn name(self) -> &'static str {
        match self {
            SquelchKind::Off => "off",
            SquelchKind::Level => "level",
            SquelchKind::Noise => "noise",
            SquelchKind::Snr => "snr",
        }
    }
    /// As kweb reads it: anything else is off.
    pub fn parse(s: &str) -> SquelchKind {
        match s {
            "level" => SquelchKind::Level,
            "noise" => SquelchKind::Noise,
            "snr" => SquelchKind::Snr,
            _ => SquelchKind::Off,
        }
    }
}

/// The VFO's squelch (3 dB hysteresis, 250 ms tail).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Squelch {
    pub kind: SquelchKind,
    /// The threshold set by kweb (level, noise); the SNR squelch has none.
    pub auto: bool,
    /// dBFS (level), dB (noise) or dB SNR (`sql`, -160..100).
    pub threshold: f64,
    /// The noise floor's percentile for the SNR squelch (5..50; the page offers 10, 20, 30, 50).
    pub pxx: u8,
}

impl Default for Squelch {
    fn default() -> Self {
        Squelch { kind: SquelchKind::Off, auto: false, threshold: 6.0, pxx: 20 }
    }
}

/// The VFO's settings as `vfo` messages set them. The frequency is not one: [`KwebAudio::tune`] sets it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VfoSettings {
    pub mode: KwebMode,
    /// The passband, Hz from the dial (lo < hi; kweb holds each to +-12 kHz).
    pub lo_hz: f64,
    pub hi_hz: f64,
    pub codec: KwebCodec,
    pub agc: KwebAgc,
    /// The manual gain, dB (-20..100): the demodulator's output (int16 scale) times 10^(dB / 20) / 100.
    pub manual_gain_db: f64,
    /// The AGC's threshold: the most gain it may apply, dB (0..100). The AGC holds the peak envelope at 12000 of
    /// 32768 (-8.7 dBFS).
    pub agc_max_gain_db: f64,
    pub hang: bool,
    /// The noise blanker: impulses above `nb_k` times the average power (2..100).
    pub nb: bool,
    pub nb_k: f64,
    pub squelch: Squelch,
    /// NFM de-emphasis.
    pub deemph: bool,
    /// CW: the tone a carrier on the dial is heard at, Hz (200..1500).
    pub cw_pitch_hz: f64,
}

impl Default for VfoSettings {
    /// A new VFO as kweb makes it (dsp.hpp `Vfo`'s defaults; the codec is kweb's own default on a multi-core board).
    fn default() -> Self {
        VfoSettings {
            mode: KwebMode::Usb,
            lo_hz: 50.0,
            hi_hz: 2700.0,
            codec: KwebCodec::Opus,
            agc: KwebAgc::Slow,
            manual_gain_db: 40.0,
            agc_max_gain_db: 70.0,
            hang: true,
            nb: false,
            nb_k: 8.0,
            squelch: Squelch::default(),
            deemph: true,
            cw_pitch_hz: 600.0,
        }
    }
}

/// A float as kweb's status writes it (`%.Nf`), for telling whether what was sent is what it shows.
fn shown(x: f64, decimals: usize) -> String {
    format!("{x:.decimals$}")
}

impl VfoSettings {
    /// kweb's VFO as its status shows it (the noise blanker's level is not shown: kweb's default, 8).
    pub fn from_state(v: &VfoState) -> VfoSettings {
        VfoSettings {
            mode: v.mode,
            lo_hz: v.lo_hz,
            hi_hz: v.hi_hz,
            codec: v.codec,
            agc: v.agc,
            manual_gain_db: v.manual_gain_db,
            agc_max_gain_db: v.agc_max_gain_db,
            hang: v.hang,
            nb: v.nb,
            nb_k: 8.0,
            squelch: v.squelch,
            deemph: v.deemph,
            cw_pitch_hz: v.cw_pitch_hz,
        }
    }

    /// These settings (as sent) where kweb's status shows the same (it rounds: lo, hi, gains and pitch to 1 Hz or
    /// dB, the squelch's threshold to 0.1), else the status's.
    pub fn merged_with(&self, v: &VfoState) -> VfoSettings {
        let keep = |sent: f64, st: f64, d: usize| if shown(sent, d) == shown(st, d) { sent } else { st };
        let mut s = VfoSettings::from_state(v);
        s.lo_hz = keep(self.lo_hz, v.lo_hz, 0);
        s.hi_hz = keep(self.hi_hz, v.hi_hz, 0);
        s.manual_gain_db = keep(self.manual_gain_db, v.manual_gain_db, 0);
        s.agc_max_gain_db = keep(self.agc_max_gain_db, v.agc_max_gain_db, 0);
        s.cw_pitch_hz = keep(self.cw_pitch_hz, v.cw_pitch_hz, 0);
        s.squelch.threshold = keep(self.squelch.threshold, v.squelch.threshold, 1);
        s.nb_k = self.nb_k;
        s
    }

    /// Held to what kweb takes (it clamps each as it reads it), so what is sent is what it keeps.
    pub fn clamped(&self) -> VfoSettings {
        let mut s = *self;
        s.lo_hz = s.lo_hz.clamp(-MAX_PASSBAND_HZ, MAX_PASSBAND_HZ);
        s.hi_hz = s.hi_hz.clamp(-MAX_PASSBAND_HZ, MAX_PASSBAND_HZ);
        s.manual_gain_db = s.manual_gain_db.clamp(-20.0, 100.0);
        s.agc_max_gain_db = s.agc_max_gain_db.clamp(0.0, 100.0);
        s.nb_k = s.nb_k.clamp(2.0, 100.0);
        s.squelch.threshold = s.squelch.threshold.clamp(-160.0, 100.0);
        s.squelch.pxx = s.squelch.pxx.clamp(5, 50);
        s.cw_pitch_hz = s.cw_pitch_hz.clamp(200.0, 1500.0);
        s
    }

    fn check(&self) -> Result<(), Error> {
        let nums = [
            self.lo_hz,
            self.hi_hz,
            self.manual_gain_db,
            self.agc_max_gain_db,
            self.nb_k,
            self.squelch.threshold,
            self.cw_pitch_hz,
        ];
        if nums.iter().any(|x| !x.is_finite()) {
            return Err(Error::Invalid("the VFO's settings must be numbers".into()));
        }
        if self.hi_hz <= self.lo_hz {
            return Err(Error::Invalid(format!(
                "the passband's low edge ({}) must be below its high edge ({})",
                self.lo_hz, self.hi_hz
            )));
        }
        Ok(())
    }
}

/// One setting in a `vfo` message.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VfoField {
    /// The frequency (taken only inside the current source: [`KwebAudio::tune`] is the way to change it).
    F(f64),
    Mode(KwebMode),
    /// lo and hi together (kweb takes them only as a pair, hi > lo).
    Passband(f64, f64),
    Codec(KwebCodec),
    Agc(KwebAgc),
    Gain(f64),
    Thr(f64),
    Hang(bool),
    Nb(bool),
    NbK(f64),
    Sqt(SquelchKind),
    SqAuto(bool),
    Sql(f64),
    Pxx(u8),
    Deemph(bool),
    Pitch(f64),
}

fn b01(b: bool) -> u8 {
    b as u8
}

/// A `vfo` message, its fields in the order given (the page's: `{t:'vfo', id, ...}`; JSON.stringify's numbers).
pub fn vfo_json(id: u8, fields: &[VfoField]) -> String {
    let mut s = format!("{{\"t\":\"vfo\",\"id\":{id}");
    for f in fields {
        let part = match *f {
            VfoField::F(x) => format!("\"f\":{}", js_number(x)),
            VfoField::Mode(m) => format!("\"mode\":\"{}\"", m.name()),
            VfoField::Passband(lo, hi) => format!("\"lo\":{},\"hi\":{}", js_number(lo), js_number(hi)),
            VfoField::Codec(c) => format!("\"codec\":\"{}\"", c.name()),
            VfoField::Agc(a) => format!("\"agc\":\"{}\"", a.name()),
            VfoField::Gain(x) => format!("\"gain\":{}", js_number(x)),
            VfoField::Thr(x) => format!("\"thr\":{}", js_number(x)),
            VfoField::Hang(b) => format!("\"hang\":{}", b01(b)),
            VfoField::Nb(b) => format!("\"nb\":{}", b01(b)),
            VfoField::NbK(x) => format!("\"nbk\":{}", js_number(x)),
            VfoField::Sqt(k) => format!("\"sqt\":\"{}\"", k.name()),
            VfoField::SqAuto(b) => format!("\"sqauto\":{}", b01(b)),
            VfoField::Sql(x) => format!("\"sql\":{}", js_number(x)),
            VfoField::Pxx(p) => format!("\"pxx\":{p}"),
            VfoField::Deemph(b) => format!("\"deemph\":{}", b01(b)),
            VfoField::Pitch(x) => format!("\"pitch\":{}", js_number(x)),
        };
        s.push(',');
        s.push_str(&part);
    }
    s.push('}');
    s
}

/// The page's `{t:'tune', f, id}` (f in whole Hz, as the page rounds it).
pub fn tune_json(id: u8, f_hz: f64) -> String {
    format!("{{\"t\":\"tune\",\"f\":{},\"id\":{id}}}", js_number(f_hz.round()))
}

/// What to send to go from `old` (`None`: nothing known, a VFO kweb is to make: everything) to `new`. A mode goes
/// with its passband (kweb would reset it), a squelch type with its threshold (kweb would reset that too, except for
/// off). The order is the page's where it sends several at once (`mode, lo, hi, codec, sqt`).
pub fn vfo_changes(old: Option<&VfoSettings>, new: &VfoSettings) -> Vec<VfoField> {
    let mut out = Vec::new();
    let o = old.copied();
    let diff = |f: &dyn Fn(&VfoSettings) -> bool| o.as_ref().is_none_or(f);
    let mode = diff(&|o| o.mode != new.mode);
    if mode {
        out.push(VfoField::Mode(new.mode));
    }
    if mode || diff(&|o| o.lo_hz != new.lo_hz || o.hi_hz != new.hi_hz) {
        out.push(VfoField::Passband(new.lo_hz, new.hi_hz));
    }
    if diff(&|o| o.codec != new.codec) {
        out.push(VfoField::Codec(new.codec));
    }
    if diff(&|o| o.agc != new.agc) {
        out.push(VfoField::Agc(new.agc));
    }
    if diff(&|o| o.manual_gain_db != new.manual_gain_db) {
        out.push(VfoField::Gain(new.manual_gain_db));
    }
    if diff(&|o| o.agc_max_gain_db != new.agc_max_gain_db) {
        out.push(VfoField::Thr(new.agc_max_gain_db));
    }
    if diff(&|o| o.hang != new.hang) {
        out.push(VfoField::Hang(new.hang));
    }
    if diff(&|o| o.nb != new.nb) {
        out.push(VfoField::Nb(new.nb));
    }
    if diff(&|o| o.nb_k != new.nb_k) {
        out.push(VfoField::NbK(new.nb_k));
    }
    let (sq, nsq) = (o.map(|o| o.squelch), new.squelch);
    let kind = sq.is_none_or(|s| s.kind != nsq.kind);
    if kind {
        out.push(VfoField::Sqt(nsq.kind));
    }
    if sq.is_none_or(|s| s.auto != nsq.auto) {
        out.push(VfoField::SqAuto(nsq.auto));
    }
    if (kind && nsq.kind != SquelchKind::Off) || sq.is_none_or(|s| s.threshold != nsq.threshold) {
        out.push(VfoField::Sql(nsq.threshold));
    }
    if sq.is_none_or(|s| s.pxx != nsq.pxx) {
        out.push(VfoField::Pxx(nsq.pxx));
    }
    if diff(&|o| o.deemph != new.deemph) {
        out.push(VfoField::Deemph(new.deemph));
    }
    if diff(&|o| o.cw_pitch_hz != new.cw_pitch_hz) {
        out.push(VfoField::Pitch(new.cw_pitch_hz));
    }
    out
}

// ---- audio frames

/// Where a frame's time came from (flags bits 2 and 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stamp {
    /// The sample's ADC tick on GPS time: sub-microsecond.
    Gps,
    /// The sample's ADC tick on the system clock (no GPS time yet): ~0.1 ms.
    SystemClock,
    /// No sample time (older gateware, no GPS): when the frame left kweb's demodulator.
    Demodulator,
}

/// An audio frame's header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioHeader {
    pub vfo: u8,
    pub codec_id: u8,
    pub flags: u8,
    pub seq: u32,
    /// Samples per channel (480; PCM12 240).
    pub samples: u32,
    pub sec: u32,
    pub nsec: u32,
    /// Seconds since the GPS clock snapshot the stamp uses (255: not from GPS; 254 at most).
    pub gps_age: u8,
}

impl AudioHeader {
    /// The VFO outside its source (kweb sends silence).
    pub fn muted(&self) -> bool {
        self.flags & 1 != 0
    }
    pub fn channels(&self) -> u8 {
        if self.flags & 2 != 0 { 2 } else { 1 }
    }
    pub fn stamp(&self) -> Stamp {
        if self.flags & 4 != 0 {
            Stamp::Gps
        } else if self.flags & 8 != 0 {
            Stamp::SystemClock
        } else {
            Stamp::Demodulator
        }
    }
    /// The stamp in seconds since 1970 (UTC): the frame's first sample at kweb's encoder input.
    pub fn utc(&self) -> f64 {
        self.sec as f64 + self.nsec as f64 * 1e-9
    }
}

/// An audio frame's header, `None` if it is not one (type 0x10, 24 bytes).
pub fn parse_audio_header(b: &[u8]) -> Option<AudioHeader> {
    if b.len() < AUDIO_HEADER || b[0] != AUDIO_TYPE {
        return None;
    }
    let u = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
    Some(AudioHeader {
        vfo: b[1],
        codec_id: b[2],
        flags: b[3],
        seq: u(4),
        samples: u(8),
        sec: u(12),
        nsec: u(16),
        gps_age: b[20],
    })
}

const ADPCM_STEP: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107,
    118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963,
    1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894,
    6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794,
    32767,
];
const ADPCM_IDX: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

/// One self-contained IMA ADPCM block (the page's `adpcm`): i16 predictor, u8 step index, u8 0, then `n` samples
/// two a byte, low nibble first; each sample written to `out[k * stride]` as pred / 32768. Returns the block's
/// length, `None` if `d` is shorter.
pub fn adpcm_decode(d: &[u8], n: usize, out: &mut [f32], stride: usize) -> Option<usize> {
    let len = 4 + n.div_ceil(2);
    if d.len() < len || out.len() < (n.max(1) - 1) * stride + 1 {
        return None;
    }
    let mut pred = i16::from_le_bytes([d[0], d[1]]) as i32;
    let mut idx = (d[2] as i32).min(88);
    for i in 0..n {
        let code = (d[4 + (i >> 1)] >> ((i & 1) * 4)) as i32 & 15;
        let step = ADPCM_STEP[idx as usize];
        let mut dq = step >> 3;
        if code & 4 != 0 {
            dq += step;
        }
        if code & 2 != 0 {
            dq += step >> 1;
        }
        if code & 1 != 0 {
            dq += step >> 2;
        }
        pred += if code & 8 != 0 { -dq } else { dq };
        pred = pred.clamp(-32768, 32767);
        idx = (idx + ADPCM_IDX[(code & 7) as usize]).clamp(0, 88);
        out[i * stride] = pred as f32 / 32768.0;
    }
    Some(len)
}

/// A decoded audio frame.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioFrame {
    pub vfo: u8,
    pub codec: KwebCodec,
    /// kweb's frame counter for the VFO.
    pub seq: u32,
    /// Frames missing just before this one (by seq: kweb skipped them for a congested connection), 0 for the first.
    pub missed: u32,
    /// 24000, or 12000 for PCM12.
    pub rate: u32,
    pub channels: u8,
    /// Interleaved if stereo, full scale ±1.0 (int16 / 32768: as the page plays them).
    pub samples: Vec<f32>,
    /// The VFO outside its source: kweb sends silence (ADPCM's is zeroed here, as the page does).
    pub muted: bool,
    pub stamp: Stamp,
    /// The stamp: UTC of the frame's first sample at kweb's encoder input ([`AudioFrame::first_sample_utc`] is the
    /// decoded first sample's).
    pub sec: u32,
    pub nsec: u32,
    /// Seconds since the GPS snapshot the stamp uses (`None`: not from GPS).
    pub gps_age_s: Option<u8>,
    /// When it arrived here (kweb sends what it has every 40 ms: arrival times jitter by that much).
    pub received: Instant,
}

impl AudioFrame {
    /// Samples per channel.
    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels.max(1) as usize
    }
    /// The stamp in seconds since 1970.
    pub fn utc(&self) -> f64 {
        self.sec as f64 + self.nsec as f64 * 1e-9
    }
    /// UTC of the first decoded sample: the stamp less the codec's delay ([`KwebCodec::delay_s`]). Sample i of
    /// the frame is at `first_sample_utc() + i / rate`.
    pub fn first_sample_utc(&self) -> f64 {
        self.utc() - self.codec.delay_s()
    }
}

/// Decodes kweb's audio frames: ADPCM and PCM12 by hand (as the page), Opus with libopus (a decoder per stream,
/// made afresh when the codec or the channels change: kweb starts a new encoder then).
pub struct AudioDecoder {
    opus: Option<(KwebCodec, u8, opus::Decoder)>,
    last_seq: [Option<u32>; 256],
    buf: Vec<f32>,
}

impl Default for AudioDecoder {
    fn default() -> Self {
        AudioDecoder::new()
    }
}

impl AudioDecoder {
    pub fn new() -> Self {
        AudioDecoder { opus: None, last_seq: [None; 256], buf: Vec::new() }
    }

    /// One binary message from kweb (an audio frame, type 0x10).
    pub fn decode(&mut self, msg: &[u8], received: Instant) -> Result<AudioFrame, String> {
        let h = parse_audio_header(msg).ok_or("not an audio frame")?;
        let codec = KwebCodec::from_id(h.codec_id).ok_or_else(|| format!("codec {}", h.codec_id))?;
        let ch = h.channels() as usize;
        let ns = h.samples as usize;
        if ns > 5760 {
            return Err(format!("{ns} samples"));
        }
        let body = &msg[AUDIO_HEADER..];
        let samples = match codec {
            KwebCodec::Adpcm => {
                // one block per channel: L, then R
                let mut out = vec![0f32; ns * ch];
                let mut off = 0;
                for c in 0..ch {
                    let len = adpcm_decode(&body[off.min(body.len())..], ns, &mut out[c..], ch)
                        .ok_or("ADPCM frame too short")?;
                    off += len;
                }
                if h.muted() {
                    out.fill(0.0);
                }
                out
            }
            KwebCodec::Pcm12 => {
                if body.len() < ns * ch * 2 {
                    return Err("PCM frame too short".into());
                }
                body[..ns * ch * 2].as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b) as f32 / 32768.0).collect()
            }
            KwebCodec::Opus | KwebCodec::OpusHq => {
                if self.opus.as_ref().is_none_or(|(c, n, _)| *c != codec || *n as usize != ch) {
                    self.opus = None;
                    let chs = if ch == 2 { opus::Channels::Stereo } else { opus::Channels::Mono };
                    let d = opus::Decoder::new(AUDIO_RATE, chs).map_err(|e| format!("Opus decoder: {e}"))?;
                    self.opus = Some((codec, ch as u8, d));
                }
                let (_, _, d) = self.opus.as_mut().unwrap();
                self.buf.resize(5760 * ch, 0.0);
                let n = d.decode_float(body, &mut self.buf, false).map_err(|e| format!("Opus: {e}"))?;
                self.buf[..n * ch].to_vec()
            }
        };
        if !codec.is_opus() {
            // (an Opus stream that stops: the next one starts a new encoder at kweb)
            self.opus = None;
        }
        let slot = &mut self.last_seq[h.vfo as usize];
        let missed = match *slot {
            Some(p) => {
                let d = h.seq.wrapping_sub(p);
                // (a seq that goes back: a new VFO with this id, counting from 0 again)
                if (1..1 << 30).contains(&d) { d - 1 } else { 0 }
            }
            None => 0,
        };
        *slot = Some(h.seq);
        Ok(AudioFrame {
            vfo: h.vfo,
            codec,
            seq: h.seq,
            missed,
            rate: codec.rate(),
            channels: ch as u8,
            samples,
            muted: h.muted(),
            stamp: h.stamp(),
            sec: h.sec,
            nsec: h.nsec,
            gps_age_s: (h.gps_age != 255).then_some(h.gps_age),
            received,
        })
    }
}

// ---- the meter, the status, notes

/// The VFO's meter (kweb's `{t:'m'}`, 5/s), measured once per DSP block.
#[derive(Clone, Debug, PartialEq)]
pub struct Meter {
    pub id: u8,
    /// The passband's power before the AGC, dBFS (re int16 full scale: 32768² = 90.3 dB).
    pub level_dbfs: f32,
    /// The passband's SNR over the noise floor, dB: level less N0 scaled to the passband's width (Hann ENBW 1.5
    /// bins). 0 until kweb has a noise floor.
    pub snr_db: f32,
    /// The noise floor N0: the pxx-th percentile of kweb's narrow-FFT bins within +-25 kHz of the VFO (its passband
    /// left out), dBFS per bin.
    pub n0_dbfs: f32,
    /// NFM: the discriminator's noise above 6 kHz, dB (arbitrary reference; falls when a carrier comes).
    pub noise_db: f32,
    /// What the squelch measures: noise for the noise squelch, SNR for SNR, else the level.
    pub measure: f32,
    /// The squelch's threshold in that unit (auto: as kweb has worked it out; -200 when it has no noise floor yet).
    pub threshold: f32,
    pub open: bool,
    pub squelch: SquelchKind,
}

/// The meters in a `{t:'m'}` message.
pub fn parse_meters(v: &Value) -> Vec<Meter> {
    let Some(a) = v.get("v").and_then(Value::as_array) else {
        return Vec::new();
    };
    let f = |m: &Value, k: &str| m.get(k).and_then(Value::as_f64).unwrap_or(0.0) as f32;
    a.iter()
        .filter_map(|m| {
            Some(Meter {
                id: m.get("id")?.as_u64()? as u8,
                level_dbfs: f(m, "level"),
                snr_db: f(m, "snr"),
                n0_dbfs: f(m, "n0"),
                noise_db: f(m, "noise"),
                measure: f(m, "m"),
                threshold: f(m, "thr"),
                open: m.get("open").and_then(Value::as_i64).unwrap_or(1) != 0,
                squelch: SquelchKind::parse(m.get("sqt").and_then(Value::as_str).unwrap_or("off")),
            })
        })
        .collect()
}

/// A VFO as kweb's status shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct VfoState {
    pub id: u8,
    /// The dial frequency, Hz.
    pub f_hz: f64,
    pub mode: KwebMode,
    pub lo_hz: f64,
    pub hi_hz: f64,
    pub agc: KwebAgc,
    /// Its passband inside its source's usable span (else muted: "parked").
    pub in_window: bool,
    pub codec: KwebCodec,
    pub channels: u8,
    pub manual_gain_db: f64,
    pub agc_max_gain_db: f64,
    pub hang: bool,
    pub nb: bool,
    pub squelch: Squelch,
    pub deemph: bool,
    pub cw_pitch_hz: f64,
}

impl VfoState {
    fn parse(v: &Value) -> Option<VfoState> {
        let n = |k: &str| v.get(k).and_then(Value::as_f64);
        let b = |k: &str| v.get(k).and_then(Value::as_i64).map(|x| x != 0);
        let s = |k: &str| v.get(k).and_then(Value::as_str);
        Some(VfoState {
            id: v.get("id")?.as_u64()? as u8,
            f_hz: n("f")?,
            mode: KwebMode::parse(s("mode")?)?,
            lo_hz: n("lo").unwrap_or(50.0),
            hi_hz: n("hi").unwrap_or(2700.0),
            agc: KwebAgc::parse(s("agc").unwrap_or("slow")),
            in_window: v.get("inwin").and_then(Value::as_bool).unwrap_or(true),
            codec: s("codec").and_then(KwebCodec::parse).unwrap_or(KwebCodec::Opus),
            channels: n("ch").unwrap_or(1.0) as u8,
            manual_gain_db: n("gain").unwrap_or(40.0),
            agc_max_gain_db: n("thr").unwrap_or(70.0),
            hang: b("hang").unwrap_or(true),
            nb: b("nb").unwrap_or(false),
            squelch: Squelch {
                kind: SquelchKind::parse(s("sqt").unwrap_or("off")),
                auto: b("sqauto").unwrap_or(false),
                threshold: n("sql").unwrap_or(6.0),
                pxx: n("pxx").unwrap_or(20.0) as u8,
            },
            deemph: b("deemph").unwrap_or(true),
            cw_pitch_hz: n("pitch").unwrap_or(600.0),
        })
    }
}

/// A source kweb offers (its status's `sources`).
#[derive(Clone, Debug, PartialEq)]
pub struct SourceInfo {
    /// kweb's key: -1 the shared free window, -2.. the configured bands, <= -1000 a listener's own receiver
    /// ([`OWN_OFFER_KEY`]: the offer of one), >= 0 a host slice.
    pub key: i32,
    pub name: String,
    /// Its centre and rate (its usable span: the middle 80 %); for an idle one, where it would start.
    pub fc_hz: f64,
    pub fs_hz: f64,
    pub users: u32,
    /// "active", "requested", "idle", "lingering", "full", "cpu", "available", "tapped", ...
    pub state: String,
    /// A configured band.
    pub fixed: bool,
    /// A host slice.
    pub range: bool,
}

impl SourceInfo {
    /// [f + lo, f + hi] inside its usable span (kweb's `covers`).
    pub fn covers(&self, f: f64, lo: f64, hi: f64) -> bool {
        covers(self.fc_hz, self.fs_hz, f, lo, hi)
    }
}

/// kweb's `covers`: [f + lo, f + hi] inside fc -+ 0.4 fs.
pub fn covers(fc: f64, fs: f64, f: f64, lo: f64, hi: f64) -> bool {
    fs > 0.0 && f + lo >= fc - 0.4 * fs && f + hi <= fc + 0.4 * fs
}

/// The board's GPS, as the status gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct GpsInfo {
    /// "no signal", "searching", "tracking", "fix".
    pub fix: String,
    /// GPS time when kweb sent the status (seconds since 1970; 0 if none).
    pub utc: f64,
    /// The measured ADC clock and its error, ppm (kweb corrects tuning by it).
    pub adc_hz: f64,
    pub ppm: f64,
}

/// kweb's status as a listener with a VFO reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioStatus {
    /// What a waterfall viewer reads (the band, users, owner, the source's state and message, the CPU, the view's
    /// provider).
    pub base: Status,
    /// kweb's id for this connection.
    pub you: u32,
    pub vfo_max: u32,
    pub vfo_per_user: u32,
    /// The source the VFOs live in: its centre, rate (usable span fc -+ 0.4 fs) and state.
    pub source_fc_hz: f64,
    pub source_fs_hz: f64,
    pub source_state: String,
    /// Its name as the page shows it ("40m", "free window", "my receiver", a host slice's range, "no source").
    pub source_name: String,
    pub sources: Vec<SourceInfo>,
    pub vfos: Vec<VfoState>,
    pub gps: Option<GpsInfo>,
    /// The ADC clipping now (null when kbridge is not there).
    pub adc_overload: Option<bool>,
}

impl AudioStatus {
    pub(crate) fn parse(v: &Value, base: Status) -> AudioStatus {
        let view = v.get("view");
        let vn = |k: &str| view.and_then(|x| x.get(k)).and_then(Value::as_f64).unwrap_or(0.0);
        let sources: Vec<SourceInfo> = v
            .get("sources")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|x| {
                        Some(SourceInfo {
                            key: x.get("key")?.as_i64()? as i32,
                            name: x.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                            fc_hz: x.get("fc").and_then(Value::as_f64).unwrap_or(0.0),
                            fs_hz: x.get("fs").and_then(Value::as_f64).unwrap_or(0.0),
                            users: x.get("users").and_then(Value::as_u64).unwrap_or(0) as u32,
                            state: x.get("state").and_then(Value::as_str).unwrap_or("").to_string(),
                            fixed: x.get("fixed").and_then(Value::as_bool).unwrap_or(false),
                            range: x.get("range").and_then(Value::as_bool).unwrap_or(false),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        // the page: the source's name in the list, else "another range" (a host slice) or "no source"
        let src = base.src;
        let source_name = sources
            .iter()
            .find(|s| s.key == src)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| if src >= 0 { "another range".into() } else { "no source".into() });
        let gps = v.get("gps").filter(|g| g.get("valid").and_then(Value::as_bool) == Some(true)).map(|g| GpsInfo {
            fix: g.get("fix").and_then(Value::as_str).unwrap_or("").to_string(),
            utc: g.get("utc").and_then(Value::as_f64).unwrap_or(0.0),
            adc_hz: g.get("adc_hz").and_then(Value::as_f64).unwrap_or(0.0),
            ppm: g.get("ppm").and_then(Value::as_f64).unwrap_or(0.0),
        });
        AudioStatus {
            you: v.get("you").and_then(|y| y.get("id")).and_then(Value::as_u64).unwrap_or(0) as u32,
            vfo_max: v.get("vfo_max").and_then(Value::as_u64).unwrap_or(0) as u32,
            vfo_per_user: v.get("vfo_per_user").and_then(Value::as_u64).unwrap_or(0) as u32,
            source_fc_hz: vn("fc"),
            source_fs_hz: vn("fs"),
            source_state: view.and_then(|x| x.get("state")).and_then(Value::as_str).unwrap_or("").to_string(),
            source_name,
            sources,
            vfos: v
                .get("vfos")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(VfoState::parse).collect())
                .unwrap_or_default(),
            gps,
            adc_overload: v.get("adc").and_then(|a| a.get("ov")).and_then(Value::as_bool),
            base,
        }
    }

    /// This client's VFO (id 0), if kweb has one for it.
    pub fn vfo(&self) -> Option<&VfoState> {
        self.vfos.iter().find(|v| v.id == VFO_ID)
    }

    /// kweb's tuning limit on this board.
    pub fn tune_max_hz(&self) -> f64 {
        tune_max_hz(self.base.top_hz)
    }
}

/// Whether `tune` to f (passband lo..hi) would have kweb move the shared free window, as its `pick_source` goes:
/// only for the owner, and only if nothing else covers f: not the current source, no running source, no band, no
/// own receiver (an existing one is moved instead, or a new one made where one is available). A host slice that is
/// not listed might still cover f: this errs on the side of saying yes.
pub fn tune_would_move_free_window(s: &AudioStatus, f: f64, lo: f64, hi: f64) -> bool {
    if !s.base.owner || !s.sources.iter().any(|x| x.key == -1) {
        return false;
    }
    if s.base.src != -99 && covers(s.source_fc_hz, s.source_fs_hz, f, lo, hi) {
        return false;
    }
    let idle = |st: &str| matches!(st, "idle" | "full" | "cpu");
    let covered =
        s.sources.iter().any(|x| x.key != OWN_OFFER_KEY && !(x.key == -1 && idle(&x.state)) && x.covers(f, lo, hi));
    let own = s.sources.iter().any(|x| x.key <= -1000 || (x.key == OWN_OFFER_KEY && x.state == "available"));
    !covered && !own
}

/// What a note is about, as far as its words tell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoteKind {
    /// The CPU guard refused something (the first VFO as joining, a mode, a codec, a source): kweb keeps what was.
    CpuBusy,
    /// `vfo_per_user` or `vfo_max` reached.
    VfoLimit,
    /// A `vfo` frequency outside the current source (refused).
    OutsideSource,
    /// No source for that frequency, or none at all ("pick a source to listen to").
    NoSource,
    /// Outside 0..tune_max.
    OutOfRange,
    /// kweb moved this listener to another source (the text names it).
    SourceChanged,
    /// This listener's own receiver moved to the frequency.
    OwnReceiverMoved,
    /// No DDC, tap or source slot free for a source.
    NoReceiver,
    /// The first VFO came after all (it had been refused for the CPU).
    AudioAvailable,
    /// A host slice this listener was on has gone.
    SourceGone,
    Other,
}

/// One of kweb's notes to the listener.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub text: String,
    pub kind: NoteKind,
}

impl Note {
    pub fn new(text: String) -> Note {
        let t = text.as_str();
        let kind = if t.starts_with("the CPU is busy") {
            NoteKind::CpuBusy
        } else if t == "VFO limit reached" {
            NoteKind::VfoLimit
        } else if t.starts_with("VFO ") && t.contains(" is outside ") {
            NoteKind::OutsideSource
        } else if t.starts_with("no source") || t == "pick a source to listen to" {
            NoteKind::NoSource
        } else if t.starts_with("frequency outside") {
            NoteKind::OutOfRange
        } else if t.starts_with("your receiver moved to") {
            NoteKind::OwnReceiverMoved
        } else if t == "audio is available now" {
            NoteKind::AudioAvailable
        } else if t.starts_with("host slice ") && t.contains(" is gone") {
            NoteKind::SourceGone
        } else if t.starts_with("no DDC is free")
            || t.starts_with("no free tap")
            || t == "all taps are in use"
            || t.starts_with("source limit reached")
        {
            NoteKind::NoReceiver
        } else if t.starts_with("now on ")
            || t.contains(": now on ")
            || t.contains("back on ")
            || t.contains("you are on ")
        {
            NoteKind::SourceChanged
        } else {
            NoteKind::Other
        };
        Note { text, kind }
    }
}

// ---- the client

/// How to connect.
#[derive(Clone, Debug)]
pub struct KwebAudioOptions {
    /// For the connection, the WebSocket handshake and kweb's first status each.
    pub timeout: Duration,
    /// Nothing at all from kweb for this long (a status each second, audio 50 frames/s): the connection is gone.
    pub data_timeout: Duration,
    /// Events the channel holds before audio frames and rows are dropped (counted in the stats).
    pub capacity: usize,
    /// Waterfall rows on this connection (as the page with its waterfall box on). Off: joins as `/ws?nowf`; rows
    /// come after [`KwebAudio::set_waterfall`]`(true)`. Either way, none until a view is set.
    pub waterfall: bool,
    /// Let a `tune` move the shared free window (kweb does that only for its owner, and only when nothing else
    /// covers the frequency). Off (the default): such a tune is refused here with [`Error::NotAllowed`].
    pub move_free_window: bool,
}

impl Default for KwebAudioOptions {
    fn default() -> Self {
        KwebAudioOptions {
            timeout: Duration::from_secs(5),
            data_timeout: Duration::from_secs(5),
            capacity: 512,
            waterfall: true,
            move_free_window: false,
        }
    }
}

/// What the connection's thread reports.
#[derive(Clone, Debug, PartialEq)]
pub enum KwebAudioEvent {
    /// The VFO's audio, 20 ms.
    Audio(AudioFrame),
    /// The VFO's meter (5/s).
    Meter(Meter),
    /// A waterfall row for the view set.
    Row(Row),
    /// What feeds the view changed (or the view did).
    Zoom(Zoom),
    Status(Box<AudioStatus>),
    /// kweb's words to the listener: refusals, moves, limits.
    Note(Note),
    /// The connection is gone; nothing follows.
    Closed(Error),
}

/// Audio counters for the session.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioStats {
    pub frames: u64,
    /// Frames kweb skipped (seq gaps).
    pub missed: u64,
    /// Frames the channel had no room for.
    pub dropped: u64,
    pub malformed: u64,
    /// Frames for a VFO other than this client's.
    pub other_vfo: u64,
    pub bytes: u64,
}

/// One listener on kweb with one VFO: its audio, its meter, and the waterfall, on one connection.
pub struct KwebAudio {
    core: Core<KwebAudioEvent>,
    move_free_window: bool,
}

impl KwebAudio {
    /// Join kweb at host:web_port as a listener with audio (as the page with its audio box on) and wait for its
    /// first status. kweb makes the VFO (id 0) on its default source as it takes the listener, if the CPU guard
    /// lets it ([`AudioStatus::vfo`]; else a [`NoteKind::CpuBusy`] note, and kweb tries again every 4 s). Audio
    /// frames and meters follow at once; rows once a view is set.
    pub fn connect(host: &str, web_port: u16, opts: KwebAudioOptions) -> Result<KwebAudio, Error> {
        let co = CoreOptions {
            timeout: opts.timeout,
            data_timeout: opts.data_timeout,
            capacity: opts.capacity,
            waterfall: opts.waterfall,
            audio: true,
        };
        Ok(KwebAudio { core: Core::connect(host, web_port, co, Some)?, move_free_window: opts.move_free_window })
    }

    /// The events: audio, meters, rows, zoom, status, notes, and `Closed` if the connection goes.
    pub fn events(&self) -> Receiver<KwebAudioEvent> {
        self.core.events()
    }

    /// kweb's latest status.
    pub fn status(&self) -> Option<AudioStatus> {
        self.core.state().status.clone()
    }

    /// The VFO as kweb's latest status shows it.
    pub fn vfo(&self) -> Option<VfoState> {
        self.core.state().status.as_ref().and_then(|s| s.vfo().cloned())
    }

    /// The VFO's settings as this client has them: kweb's last status, with what was sent since.
    pub fn vfo_settings(&self) -> Option<VfoSettings> {
        self.core.state().vfo.settings
    }

    /// The latest meter.
    pub fn meter(&self) -> Option<Meter> {
        self.core.state().meter.clone()
    }

    /// Listen to f Hz (rounded to 1 Hz, as the page does): kweb keeps the source if it covers the passband there,
    /// else moves this listener to one that does (a [`NoteKind::SourceChanged`] note) or says none can
    /// ([`NoteKind::NoSource`]). Refused here outside 0..tune_max, and when it would move the shared free window
    /// (unless [`KwebAudioOptions::move_free_window`]).
    pub fn tune(&self, f_hz: f64) -> Result<(), Error> {
        let st = self.core.state();
        let top = st.status.as_ref().map_or(crate::kweb::DEFAULT_TOP_HZ, |s| s.base.top_hz);
        let f = f_hz.round();
        if !(f > 0.0 && f <= tune_max_hz(top)) {
            return Err(Error::Invalid(format!("{} kHz is outside 0..{:.1} MHz", f_hz / 1e3, tune_max_hz(top) / 1e6)));
        }
        let (lo, hi) = st.vfo.settings.map_or((50.0, 2700.0), |v| (v.lo_hz, v.hi_hz));
        if !self.move_free_window
            && let Some(s) = &st.status
            && tune_would_move_free_window(s, f, lo, hi)
        {
            return Err(Error::NotAllowed(format!(
                "nothing covers {:.3} kHz but the shared free window, which this listener (the owner) would move",
                f / 1e3
            )));
        }
        drop(st);
        self.core.send(tune_json(VFO_ID, f))
    }

    /// The VFO's settings: one `vfo` message with what differs from [`KwebAudio::vfo_settings`] (nothing differs:
    /// nothing sent). Held first to what kweb takes ([`VfoSettings::clamped`]). A mode change takes the passband
    /// with it, a squelch type its threshold. kweb may still refuse a mode or a codec for the CPU (a note, and the
    /// next status shows the old one). With no VFO yet, kweb makes one (at its source's centre).
    pub fn set_vfo(&self, v: &VfoSettings) -> Result<(), Error> {
        v.check()?;
        let v = v.clamped();
        let msg = {
            let mut st = self.core.state();
            if let Some(e) = &st.closed {
                return Err(e.clone());
            }
            let have_vfo = st.status.as_ref().is_some_and(|s| s.vfo().is_some());
            let base = if have_vfo { st.vfo.settings } else { None };
            let fields = vfo_changes(base.as_ref(), &v);
            if fields.is_empty() {
                return Ok(());
            }
            st.vfo.settings = Some(v);
            st.vfo.t_sent = Some(Instant::now());
            vfo_json(VFO_ID, &fields)
        };
        self.core.send(msg)
    }

    /// What kweb last said feeds the view.
    pub fn zoom(&self) -> Option<Zoom> {
        self.core.state().zoom.as_deref().cloned()
    }

    /// The view last sent.
    pub fn view(&self) -> Option<View> {
        self.core.state().view
    }

    /// The waterfall's view, as [`crate::KwebWaterfall::set_view`]: anywhere in the band, apart from the VFO's
    /// source (kweb never moves it itself).
    pub fn set_view(&self, center_hz: f64, span_hz: f64, width_px: u32) -> Result<View, Error> {
        self.core.set_view(center_hz, span_hz, width_px)
    }

    /// The view by its edges, as [`crate::KwebWaterfall::set_edges`].
    pub fn set_edges(&self, f0: f64, f1: f64, width_px: u32) -> Result<View, Error> {
        self.core.set_edges(f0, f1, width_px)
    }

    /// Shown or hidden, as the page's tab (hidden: no rows; the audio goes on).
    pub fn set_visible(&self, on: bool) -> Result<(), Error> {
        self.core.send(vis_json(on))
    }

    /// The waterfall on or off, as the page's box (the audio goes on either way).
    pub fn set_waterfall(&self, on: bool) -> Result<(), Error> {
        self.core.send(wf_json(on))
    }

    /// The waterfall's counters.
    pub fn stats(&self) -> KwebStats {
        self.core.state().stats.clone()
    }

    pub fn audio_stats(&self) -> AudioStats {
        self.core.state().audio.clone()
    }

    /// Whether the connection is gone, and why.
    pub fn closed(&self) -> Option<Error> {
        self.core.closed()
    }

    /// Leave kweb (a WebSocket close: kweb drops this listener and its VFO).
    pub fn close(mut self) {
        self.core.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_as_kweb_names_them() {
        let names: Vec<&str> = KwebMode::ALL.iter().map(|m| m.name()).collect();
        assert_eq!(names, ["usb", "lsb", "cw", "am", "amn", "sam", "sau", "sal", "sas", "nfm", "iq"]);
        for m in KwebMode::ALL {
            assert_eq!(KwebMode::parse(m.name()), Some(m));
        }
        assert_eq!(KwebMode::parse("ft8"), None);
        assert_eq!(KwebMode::Sas.channels(), 2);
        assert_eq!(KwebMode::Iq.channels(), 2);
        assert_eq!(KwebMode::Sam.channels(), 1);
        assert_eq!(KwebMode::Lsb.default_passband(), (-2700.0, -50.0));
        assert_eq!(KwebMode::Nfm.default_passband(), (-6000.0, 6000.0));
        assert_eq!(KwebAgc::parse("nonsense"), KwebAgc::Slow);
        assert_eq!(SquelchKind::parse("x"), SquelchKind::Off);
        for c in [KwebCodec::Adpcm, KwebCodec::Opus, KwebCodec::Pcm12, KwebCodec::OpusHq] {
            assert_eq!(KwebCodec::from_id(c.id()), Some(c));
            assert_eq!(KwebCodec::parse(c.name()), Some(c));
        }
        assert_eq!(tune_max_hz(33_333_300.0), 33.3e6);
        assert_eq!(tune_max_hz(62_500_000.0), 62.5e6);
    }

    #[test]
    fn changes_go_with_what_kweb_would_reset() {
        let a = VfoSettings::default();
        assert!(vfo_changes(Some(&a), &a).is_empty());
        // a mode: its passband with it, even unchanged
        let b = VfoSettings { mode: KwebMode::Cw, ..a };
        assert_eq!(vfo_changes(Some(&a), &b), [VfoField::Mode(KwebMode::Cw), VfoField::Passband(50.0, 2700.0)]);
        // a squelch type: its threshold with it (not for off)
        let c = VfoSettings { squelch: Squelch { kind: SquelchKind::Level, threshold: -95.0, ..a.squelch }, ..a };
        assert_eq!(vfo_changes(Some(&a), &c), [VfoField::Sqt(SquelchKind::Level), VfoField::Sql(-95.0)]);
        assert_eq!(vfo_changes(Some(&c), &a), [VfoField::Sqt(SquelchKind::Off), VfoField::Sql(6.0)]);
        let d = VfoSettings { squelch: Squelch { kind: SquelchKind::Off, threshold: 6.0, ..a.squelch }, ..c };
        assert_eq!(vfo_changes(Some(&c), &d), [VfoField::Sqt(SquelchKind::Off), VfoField::Sql(6.0)]);
        // the digital start as the page sends it: mode, lo, hi, codec, sqt
        let e = VfoSettings { lo_hz: 100.0, hi_hz: 3100.0, codec: KwebCodec::Pcm12, ..a };
        assert_eq!(
            vfo_json(
                0,
                &vfo_changes(
                    Some(&VfoSettings {
                        mode: KwebMode::Lsb,
                        squelch: Squelch { kind: SquelchKind::Snr, ..a.squelch },
                        ..a
                    }),
                    &e
                )
            ),
            r#"{"t":"vfo","id":0,"mode":"usb","lo":100,"hi":3100,"codec":"pcm12","sqt":"off"}"#
        );
        // nothing known: everything
        assert_eq!(
            vfo_json(0, &vfo_changes(None, &a)),
            r#"{"t":"vfo","id":0,"mode":"usb","lo":50,"hi":2700,"codec":"opus","agc":"slow","gain":40,"thr":70,"hang":1,"nb":0,"nbk":8,"sqt":"off","sqauto":0,"sql":6,"pxx":20,"deemph":1,"pitch":600}"#
        );
    }

    #[test]
    fn settings_held_to_what_kweb_takes() {
        let s = VfoSettings {
            lo_hz: -15000.0,
            hi_hz: 13000.0,
            manual_gain_db: 120.0,
            agc_max_gain_db: -3.0,
            nb_k: 1.0,
            cw_pitch_hz: 100.0,
            squelch: Squelch { pxx: 70, threshold: -200.0, ..Squelch::default() },
            ..VfoSettings::default()
        }
        .clamped();
        assert_eq!((s.lo_hz, s.hi_hz, s.manual_gain_db, s.agc_max_gain_db), (-12000.0, 12000.0, 100.0, 0.0));
        assert_eq!((s.nb_k, s.cw_pitch_hz, s.squelch.pxx, s.squelch.threshold), (2.0, 200.0, 50, -160.0));
        assert!(VfoSettings { lo_hz: 100.0, hi_hz: 100.0, ..VfoSettings::default() }.check().is_err());
        assert!(VfoSettings { lo_hz: f64::NAN, ..VfoSettings::default() }.check().is_err());
    }

    fn state(v: &str) -> VfoState {
        VfoState::parse(&serde_json::from_str(v).unwrap()).unwrap()
    }

    #[test]
    fn what_was_sent_kept_where_the_status_rounds_it() {
        // as main.cpp's status formats a VFO
        let k = state(
            r#"{"id":0,"f":7074000.0,"mode":"usb","lo":50,"hi":2701,"agc":"manual","inwin":true,"codec":"pcm12","ch":1,"gain":41,"thr":70,"hang":1,"nb":0,"anf":0,"nr":0,"sqt":"snr","sqauto":0,"sql":6.3,"pxx":20,"deemph":1,"pitch":600}"#,
        );
        assert_eq!(
            (k.f_hz, k.mode, k.agc, k.codec, k.squelch.kind),
            (7.074e6, KwebMode::Usb, KwebAgc::Manual, KwebCodec::Pcm12, SquelchKind::Snr)
        );
        let sent = VfoSettings {
            hi_hz: 2700.6,
            manual_gain_db: 40.6,
            squelch: Squelch { kind: SquelchKind::Snr, threshold: 6.26, ..Squelch::default() },
            nb_k: 12.0,
            ..VfoSettings::default()
        };
        let m = sent.merged_with(&k);
        assert_eq!((m.hi_hz, m.manual_gain_db, m.squelch.threshold, m.nb_k), (2700.6, 40.6, 6.26, 12.0));
        // where it differs, kweb's
        let m = VfoSettings { manual_gain_db: 30.0, lo_hz: 100.0, ..sent }.merged_with(&k);
        assert_eq!((m.manual_gain_db, m.lo_hz, m.agc, m.codec), (41.0, 50.0, KwebAgc::Manual, KwebCodec::Pcm12));
    }

    #[test]
    fn notes_by_their_words() {
        let k = |t: &str| Note::new(t.to_string()).kind;
        assert_eq!(k("the CPU is busy: audio needs ~4.2 %, 1.0 % is free: waterfalls only for now"), NoteKind::CpuBusy);
        assert_eq!(k("the CPU is busy: sas needs ~1.6 %, 0.0 % is free"), NoteKind::CpuBusy);
        assert_eq!(k("VFO limit reached"), NoteKind::VfoLimit);
        assert_eq!(
            k(
                "VFO A: 14074.00 kHz is outside 40m (7.000\u{2013}7.200 MHz). Use \"go to\" or \"listen to\" to change band."
            ),
            NoteKind::OutsideSource
        );
        assert_eq!(k("no source covers 14074 kHz now (none running, none free)"), NoteKind::NoSource);
        assert_eq!(k("no source or audio for that frequency now"), NoteKind::NoSource);
        assert_eq!(k("pick a source to listen to"), NoteKind::NoSource);
        assert_eq!(k("frequency outside 0..33.3 MHz"), NoteKind::OutOfRange);
        assert_eq!(k("now on 40m"), NoteKind::SourceChanged);
        assert_eq!(k("your receiver moved to 7074 kHz"), NoteKind::OwnReceiverMoved);
        assert_eq!(k("audio is available now"), NoteKind::AudioAvailable);
        assert_eq!(k("no DDC is free for web listeners ([pool] web_ddcs = 4, all in use)"), NoteKind::NoReceiver);
        assert_eq!(k("all taps are in use"), NoteKind::NoReceiver);
        assert_eq!(k("host slice 3 is gone: back to 40m"), NoteKind::SourceGone);
        assert_eq!(k("40m can't start now (no DDC): back on free window"), NoteKind::SourceChanged);
        assert_eq!(k("wrong password"), NoteKind::Other);
    }

    fn status(owner: bool, src: i32, view: (f64, f64), sources: &str) -> AudioStatus {
        let s = format!(
            r#"{{"t":"status","top":33333300.0,"you":{{"id":4,"owner":{owner}}},"users":1,"vfo_max":20,"vfo_per_user":4,"ddc":{{"state":"active"}},"src":{src},"view":{{"fc":{},"fs":{},"state":"active"}},"sources":[{sources}],"msg":"","vfos":[]}}"#,
            view.0, view.1
        );
        let v: Value = serde_json::from_str(&s).unwrap();
        let Some(crate::kweb::ServerText::Status(b)) = crate::kweb::parse_value(&v) else { panic!() };
        AudioStatus::parse(&v, *b)
    }

    #[test]
    fn a_tune_that_would_move_the_free_window() {
        let free =
            r#"{"key":-1,"name":"free window","fc":7100000.0,"fs":260416.7,"users":1,"state":"active","fixed":false}"#;
        let band = r#"{"key":-2,"name":"20m","fc":14175000.0,"fs":520833.3,"users":0,"state":"idle","fixed":true}"#;
        let own_full = r#"{"key":-100,"name":"my own receiver","fc":0,"fs":65231.0,"users":0,"state":"full"}"#;
        let own_ok = r#"{"key":-100,"name":"my own receiver","fc":0,"fs":65231.0,"users":0,"state":"available"}"#;
        let s = status(true, -1, (7.1e6, 260416.7), &[free, band, own_full].join(","));
        assert_eq!(s.source_name, "free window");
        // inside the current source, in a band: no move
        assert!(!tune_would_move_free_window(&s, 7.074e6, 50.0, 2700.0));
        assert!(!tune_would_move_free_window(&s, 14.074e6, 50.0, 2700.0));
        // nothing else: the free window would move
        assert!(tune_would_move_free_window(&s, 10.136e6, 50.0, 2700.0));
        // the passband past the source's edge counts (kweb's covers)
        assert!(tune_would_move_free_window(&s, 7.1e6 + 0.4 * 260416.7 - 100.0, 50.0, 2700.0));
        // not the owner, or an own receiver available: no move
        assert!(!tune_would_move_free_window(
            &status(false, -1, (7.1e6, 260416.7), &[free, band].join(",")),
            10.136e6,
            50.0,
            2700.0
        ));
        assert!(!tune_would_move_free_window(
            &status(true, -1, (7.1e6, 260416.7), &[free, own_ok].join(",")),
            10.136e6,
            50.0,
            2700.0
        ));
        // no free window on this kweb
        assert!(!tune_would_move_free_window(&status(true, -2, (14.175e6, 520833.3), band), 10.136e6, 50.0, 2700.0));
    }

    #[test]
    fn meters_as_kweb_writes_them() {
        let v: Value = serde_json::from_str(r#"{"t":"m","v":[{"id":0,"level":-98.4,"snr":12.5,"n0":-131.2,"noise":77.0,"m":12.5,"thr":6.0,"open":1,"sqt":"snr"},{"id":200,"level":-50.0,"snr":0.0,"n0":-150.0,"noise":-60.0,"m":-50.0,"thr":-200.0,"open":0,"sqt":"off"}]}"#).unwrap();
        let m = parse_meters(&v);
        assert_eq!(m.len(), 2);
        assert_eq!((m[0].id, m[0].level_dbfs, m[0].snr_db, m[0].n0_dbfs), (0, -98.4, 12.5, -131.2));
        assert_eq!((m[0].measure, m[0].threshold, m[0].open, m[0].squelch), (12.5, 6.0, true, SquelchKind::Snr));
        assert!(!m[1].open);
    }

    #[test]
    fn adpcm_short_blocks() {
        let mut out = [0f32; 4];
        assert_eq!(adpcm_decode(&[0, 0, 0, 0, 0x77], 2, &mut out, 1), Some(5));
        assert_eq!(adpcm_decode(&[0, 0, 0, 0], 2, &mut out, 1), None);
        // a step index past the table (not kweb's) is held to its end
        assert!(adpcm_decode(&[0, 0, 200, 0, 0x07], 2, &mut out, 1).is_some());
        let mut d = AudioDecoder::new();
        let mut h = vec![0x10, 0, 1, 0];
        h.extend(0u32.to_le_bytes());
        h.extend(480u32.to_le_bytes());
        h.extend([0u8; 12]);
        assert!(d.decode(&h, Instant::now()).is_err());
        h[2] = 9;
        assert!(d.decode(&h, Instant::now()).is_err());
        assert!(d.decode(&h[..10], Instant::now()).is_err());
    }
}
