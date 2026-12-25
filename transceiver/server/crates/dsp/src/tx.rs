//! The transmit chain: microphone audio (48 kHz) to complex baseband I/Q (48 kS/s), in fixed 20 ms blocks.
//!
//! One structure, stages bypassed in place (never removed), so the delay and the filters don't change with the
//! settings (`plans/transceiver-tx-audio.md` §3):
//!
//!  0 DC block · 2 mic gain · 2a Input NR (`input_nr.rs`) · 2b noise gate, after Input NR so the noise it took out doesn't open it (with its look-ahead delay: `gate.rs`) · 3 downward expander · 4 phase rotator · 5 pre-filter (HP, LP) · 6 parametric EQ ·
//!  6b de-esser, bass enhancer and exciter (`enhance.rs`) · 7 leveller (the AF AGC) · 8 compressor · 9 bp0 (analytic band-pass: the SSB signal) · 10 envelope clipper ·
//!  11 bp1 · 12 CESSB · 13 bp2 (final, linear phase: defines the emission) · 13a peak leveller (SSB voice: the
//!  syllables' peaks brought to the ALC's ceiling, whatever the mic's level and the settings before it, so every
//!  profile reaches the radio's full peak power) · 13b post gain (SSB voice: the finished audio driven into the
//!  ALC, for density without more clipping) · 14 headroom and ALC (a look-ahead limiter whose ceiling no sample
//!  passes) · 15 start and end ramps.
//!
//! AM and FM share stages 0–8; their modulators replace 9–13 and the ALC follows.
//! Baseband convention: a positive frequency is above the carrier (USB at +f).

use num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use std::collections::VecDeque;
use std::f32::consts::PI;
use std::sync::Arc;

pub const RATE: f32 = 48_000.0;
/// Samples per block (20 ms).
pub const BLOCK: usize = 960;

fn db(x: f32) -> f32 {
    20.0 * x.max(1e-10).log10()
}

fn undb(d: f32) -> f32 {
    10f32.powf(d / 20.0)
}

/// One-pole coefficient for a time constant.
fn coef(tau_s: f32) -> f32 {
    if tau_s <= 0.0 { 1.0 } else { 1.0 - (-1.0 / (tau_s * RATE)).exp() }
}

// ---------------------------------------------------------------------------------------------------------------
// Biquads (RBJ Audio EQ Cookbook)

#[derive(Clone, Copy, Debug, Default)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    fn from(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Biquad {
        Biquad {
            b0: (b0 / a0) as f32,
            b1: (b1 / a0) as f32,
            b2: (b2 / a0) as f32,
            a1: (a1 / a0) as f32,
            a2: (a2 / a0) as f32,
            z1: 0.0,
            z2: 0.0,
        }
    }
    pub fn unity() -> Biquad {
        Biquad { b0: 1.0, ..Default::default() }
    }
    fn w(f: f32) -> (f64, f64) {
        Self::w_at(f, RATE as f32)
    }
    fn w_at(f: f32, fs: f32) -> (f64, f64) {
        let w = 2.0 * std::f64::consts::PI * (f as f64).clamp(1.0, 0.48 * fs as f64) / fs as f64;
        (w.cos(), w.sin())
    }
    pub fn highpass(f: f32, q: f32) -> Biquad {
        let (c, s) = Self::w(f);
        let a = s / (2.0 * q as f64);
        Biquad::from((1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0, 1.0 + a, -2.0 * c, 1.0 - a)
    }
    pub fn lowpass(f: f32, q: f32) -> Biquad {
        let (c, s) = Self::w(f);
        let a = s / (2.0 * q as f64);
        Biquad::from((1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0, 1.0 + a, -2.0 * c, 1.0 - a)
    }
    /// First order (6 dB/octave), bilinear with the corner prewarped.
    pub fn highpass1(f: f32) -> Biquad {
        let k = (std::f64::consts::PI * (f as f64).clamp(1.0, 0.48 * RATE as f64) / RATE as f64).tan();
        Biquad::from(1.0, -1.0, 0.0, 1.0 + k, k - 1.0, 0.0)
    }
    pub fn lowpass1(f: f32) -> Biquad {
        let k = (std::f64::consts::PI * (f as f64).clamp(1.0, 0.48 * RATE as f64) / RATE as f64).tan();
        Biquad::from(k, k, 0.0, 1.0 + k, k - 1.0, 0.0)
    }
    pub fn bandpass(f: f32, q: f32) -> Biquad {
        let (c, s) = Self::w(f);
        let a = s / (2.0 * q as f64);
        Biquad::from(a, 0.0, -a, 1.0 + a, -2.0 * c, 1.0 - a)
    }
    pub fn peak(f: f32, gain_db: f32, q: f32) -> Biquad {
        Self::peak_at(RATE as f32, f, gain_db, q)
    }
    /// A peaking filter at sample rate `fs`.
    pub fn peak_at(fs: f32, f: f32, gain_db: f32, q: f32) -> Biquad {
        let (c, s) = Self::w_at(f, fs);
        let a = 10f64.powf(gain_db as f64 / 40.0);
        let al = s / (2.0 * q as f64);
        Biquad::from(1.0 + al * a, -2.0 * c, 1.0 - al * a, 1.0 + al / a, -2.0 * c, 1.0 - al / a)
    }
    pub fn low_shelf(f: f32, gain_db: f32, q: f32) -> Biquad {
        Self::low_shelf_at(RATE as f32, f, gain_db, q)
    }
    pub fn low_shelf_at(fs: f32, f: f32, gain_db: f32, q: f32) -> Biquad {
        let (c, s) = Self::w_at(f, fs);
        let a = 10f64.powf(gain_db as f64 / 40.0);
        let al = s / (2.0 * q as f64);
        let sa = 2.0 * a.sqrt() * al;
        Biquad::from(
            a * ((a + 1.0) - (a - 1.0) * c + sa),
            2.0 * a * ((a - 1.0) - (a + 1.0) * c),
            a * ((a + 1.0) - (a - 1.0) * c - sa),
            (a + 1.0) + (a - 1.0) * c + sa,
            -2.0 * ((a - 1.0) + (a + 1.0) * c),
            (a + 1.0) + (a - 1.0) * c - sa,
        )
    }
    pub fn high_shelf(f: f32, gain_db: f32, q: f32) -> Biquad {
        Self::high_shelf_at(RATE as f32, f, gain_db, q)
    }
    pub fn high_shelf_at(fs: f32, f: f32, gain_db: f32, q: f32) -> Biquad {
        let (c, s) = Self::w_at(f, fs);
        let a = 10f64.powf(gain_db as f64 / 40.0);
        let al = s / (2.0 * q as f64);
        let sa = 2.0 * a.sqrt() * al;
        Biquad::from(
            a * ((a + 1.0) + (a - 1.0) * c + sa),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * c),
            a * ((a + 1.0) + (a - 1.0) * c - sa),
            (a + 1.0) - (a - 1.0) * c + sa,
            2.0 * ((a - 1.0) - (a + 1.0) * c),
            (a + 1.0) - (a - 1.0) * c - sa,
        )
    }
    /// FM emphasis, first order, 0 dB at 1 kHz: pre-emphasis rises 6 dB an octave from `f1` to `f2` (a zero at
    /// f1, a pole at f2); de-emphasis is its inverse.
    pub fn emphasis(f1: f32, f2: f32, fs: f32, de: bool) -> Biquad {
        let (w1, w2) = (std::f64::consts::TAU * f1 as f64, std::f64::consts::TAU * f2 as f64);
        let (wz, wp) = if de { (w2, w1) } else { (w1, w2) };
        // Bilinear: s = K(1 − z⁻¹)/(1 + z⁻¹), H(s) = (1 + s/wz)/(1 + s/wp).
        let k = 2.0 * fs as f64;
        let mut b = Biquad::from(1.0 + k / wz, 1.0 - k / wz, 0.0, 1.0 + k / wp, 1.0 - k / wp, 0.0);
        let g = 10f32.powf(-b.response_db_at(1_000.0, fs) / 20.0);
        b.b0 *= g;
        b.b1 *= g;
        b
    }
    /// Keep the state, take another's coefficients (parameter changes without a click).
    pub fn retune(&mut self, o: Biquad) {
        let (z1, z2) = (self.z1, self.z2);
        *self = o;
        self.z1 = z1;
        self.z2 = z2;
    }
    #[inline]
    pub fn run(&mut self, x: f32) -> f32 {
        // Transposed direct form II.
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
    /// |H| in dB at f.
    pub fn response_db(&self, f: f32) -> f32 {
        self.response_db_at(f, RATE)
    }
    /// |H| in dB at f, for a filter running at `fs`.
    pub fn response_db_at(&self, f: f32, fs: f32) -> f32 {
        let w = 2.0 * PI * f / fs;
        let z1 = Complex32::from_polar(1.0, -w);
        let z2 = z1 * z1;
        let n = self.b0 + self.b1 * z1 + self.b2 * z2;
        let d = 1.0 + self.a1 * z1 + self.a2 * z2;
        db((n / d).norm())
    }
}

/// A Butterworth high-pass or low-pass of any order (1..8): its second-order sections, and a first-order one for an
/// odd order.
pub fn butterworth(f: f32, order: u32, high: bool) -> Vec<Biquad> {
    let order = order.clamp(1, 8) as usize;
    let mut v: Vec<Biquad> = butterworth_q(order)
        .into_iter()
        .map(|q| if high { Biquad::highpass(f, q) } else { Biquad::lowpass(f, q) })
        .collect();
    if order % 2 == 1 {
        v.push(if high { Biquad::highpass1(f) } else { Biquad::lowpass1(f) });
    }
    v
}

/// Butterworth Q for the sections of an order-n filter (the pairs of poles; an odd order's real pole apart).
fn butterworth_q(order: usize) -> Vec<f32> {
    let n = order / 2;
    (0..n).map(|k| 1.0 / (2.0 * ((2 * k + 1) as f32 * PI / (2 * order) as f32).sin())).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// Complex FIR by overlap-save, one 960-sample block at a time (latency: the filter's own group delay).

pub struct FftFir {
    n: usize,
    m: usize,
    h: Vec<Complex32>,
    hist: Vec<Complex32>,
    buf: Vec<Complex32>,
    fwd: Arc<dyn Fft<f32>>,
    inv: Arc<dyn Fft<f32>>,
    scratch: Vec<Complex32>,
}

fn i0(x: f64) -> f64 {
    let (mut s, mut t) = (1.0, 1.0);
    for k in 1..60 {
        t *= (x / (2.0 * k as f64)).powi(2);
        s += t;
        if t < 1e-17 * s {
            break;
        }
    }
    s
}

/// A complex band-pass from lo to hi Hz (signed; lo < hi), Kaiser windowed, `taps` odd, gain `gain` in the band.
pub fn bandpass_taps(lo: f32, hi: f32, taps: usize, beta: f64, gain: f32) -> Vec<Complex32> {
    let mid = (taps - 1) as f64 / 2.0;
    let (wl, wh) =
        (2.0 * std::f64::consts::PI * lo as f64 / RATE as f64, 2.0 * std::f64::consts::PI * hi as f64 / RATE as f64);
    (0..taps)
        .map(|k| {
            let t = k as f64 - mid;
            let x = t / mid;
            let w = i0(beta * (1.0 - x * x).max(0.0).sqrt()) / i0(beta);
            let v = if t == 0.0 {
                num_complex::Complex64::new((wh - wl) / (2.0 * std::f64::consts::PI), 0.0)
            } else {
                // (e^{j wh t} − e^{j wl t}) / (j 2π t)
                let d =
                    num_complex::Complex64::from_polar(1.0, wh * t) - num_complex::Complex64::from_polar(1.0, wl * t);
                d / num_complex::Complex64::new(0.0, 2.0 * std::f64::consts::PI * t)
            };
            let v = v * w * gain as f64;
            Complex32::new(v.re as f32, v.im as f32)
        })
        .collect()
}

impl FftFir {
    pub fn new(taps: Vec<Complex32>) -> FftFir {
        let m = taps.len();
        let n = (BLOCK + m - 1).next_power_of_two();
        let mut p = FftPlanner::<f32>::new();
        let fwd = p.plan_fft_forward(n);
        let inv = p.plan_fft_inverse(n);
        let mut s = FftFir {
            n,
            m,
            h: vec![Complex32::default(); n],
            hist: vec![Complex32::default(); m - 1],
            buf: vec![Complex32::default(); n],
            scratch: vec![Complex32::default(); fwd.get_inplace_scratch_len().max(inv.get_inplace_scratch_len())],
            fwd,
            inv,
        };
        s.set_taps(&taps);
        s
    }
    /// New taps of the same length (the history is kept).
    pub fn set_taps(&mut self, taps: &[Complex32]) {
        assert_eq!(taps.len(), self.m);
        self.h.fill(Complex32::default());
        self.h[..self.m].copy_from_slice(taps);
        self.fwd.process_with_scratch(&mut self.h, &mut self.scratch);
        let k = 1.0 / self.n as f32;
        for v in self.h.iter_mut() {
            *v *= k;
        }
    }
    pub fn delay(&self) -> usize {
        (self.m - 1) / 2
    }
    pub fn reset(&mut self) {
        self.hist.fill(Complex32::default());
    }
    /// One block in place.
    pub fn process(&mut self, x: &mut [Complex32]) {
        assert_eq!(x.len(), BLOCK);
        let h = self.m - 1;
        self.buf[..h].copy_from_slice(&self.hist);
        self.buf[h..h + BLOCK].copy_from_slice(x);
        self.buf[h + BLOCK..].fill(Complex32::default());
        self.hist.copy_from_slice(&self.buf[BLOCK..BLOCK + h]);
        self.fwd.process_with_scratch(&mut self.buf, &mut self.scratch);
        for (b, f) in self.buf.iter_mut().zip(&self.h) {
            *b *= f;
        }
        self.inv.process_with_scratch(&mut self.buf, &mut self.scratch);
        x.copy_from_slice(&self.buf[h..h + BLOCK]);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Settings

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TxMode {
    Usb,
    Lsb,
    /// USB and LSB with every audio process off (data modes).
    DigU,
    DigL,
    Am,
    Fm,
}

impl TxMode {
    pub fn is_data(self) -> bool {
        matches!(self, TxMode::DigU | TxMode::DigL)
    }
    pub fn is_ssb(self) -> bool {
        matches!(self, TxMode::Usb | TxMode::Lsb | TxMode::DigU | TxMode::DigL)
    }
    pub fn lower(self) -> bool {
        matches!(self, TxMode::Lsb | TxMode::DigL)
    }
}

pub use crate::eq::{EqBand, EqKind};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Expander {
    pub on: bool,
    pub threshold_dbfs: f32,
    pub ratio: f32,
    /// The deepest reduction, dB (negative).
    pub range_db: f32,
    pub attack_ms: f32,
    pub hold_ms: f32,
    pub release_ms: f32,
    pub hysteresis_db: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Leveller {
    pub on: bool,
    pub target_dbfs: f32,
    pub max_gain_db: f32,
    pub decay_ms: f32,
    /// Below this the gain holds (pauses don't pump up room noise).
    pub freeze_dbfs: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Compressor {
    pub on: bool,
    pub threshold_dbfs: f32,
    pub ratio: f32,
    pub knee_db: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TxParams {
    pub mode: TxMode,
    /// Passband edges, Hz from the carrier, as positive audio frequencies (LSB mirrors them). AM/FM: `high_hz` is
    /// the audio bandwidth.
    pub low_hz: f32,
    pub high_hz: f32,
    pub mic_gain_db: f32,
    /// Input NR: room noise out of the microphone's audio (voice modes; on in every voice profile).
    pub input_nr: crate::input_nr::InputNrParams,
    pub gate: crate::gate::GateParams,
    pub expander: Expander,
    pub deesser: crate::enhance::DeEsserParams,
    pub enhancer: crate::enhance::EnhancerParams,
    /// Phase rotator sections (0: off) and corner.
    pub rotator_sections: u32,
    pub rotator_hz: f32,
    /// Pre-filter: high-pass and low-pass (0: off), Butterworth, each its order (1..8: 6 to 48 dB/octave).
    pub prefilter_hp_hz: f32,
    pub prefilter_lp_hz: f32,
    pub prefilter_hp_order: u32,
    pub prefilter_lp_order: u32,
    pub eq_on: bool,
    /// Graphic mode: `eq` holds the ten faders (peaks at `eq::GRAPHIC_HZ`), solved for a true response when run.
    pub eq_graphic: bool,
    /// The bands (parametric: up to ten, as set; graphic: the faders).
    pub eq: Vec<EqBand>,
    /// The microphone's correction ("match my voice"): ten graphic faders at `eq::GRAPHIC_HZ` (dB), ahead of the
    /// profile's EQ; empty: none. Voice modes only.
    pub voice_eq: Vec<f32>,
    pub leveller: Leveller,
    pub compressor: Compressor,
    /// Envelope clip depth, dB (0: no clipping); None: the clipper off.
    pub clip_db: Option<f32>,
    pub cessb: bool,
    /// ALC release, ms.
    pub alc_release_ms: f32,
    /// Post gain, dB (0..12): SSB voice driven this much into the ALC (a look-ahead limiter), so the average power
    /// rises with the peaks held; the ALC meter shows what it takes off.
    pub post_gain_db: f32,
    /// AM: carrier level relative to the peak envelope (0.25..0.5); FM: peak deviation, Hz.
    pub am_carrier: f32,
    pub fm_deviation_hz: f32,
    /// FM: pre-emphasis (6 dB an octave, 300 Hz to 3 kHz, 0 dB at 1 kHz).
    pub fm_preemphasis: bool,
    /// FM: the CTCSS tone sent under the audio (Hz; 0: none), at 15% of the deviation, the voice high-passed at
    /// 300 Hz to keep clear of it.
    pub fm_ctcss_hz: f32,
    /// The multiband compressor and post-EQ, after the compressor (voice modes only).
    pub cfc: crate::cfc::CfcSpec,
    /// The peak leveller (SSB voice: on in every profile; off only to measure the chain's own response).
    pub peak_leveller: bool,
    /// A constant envelope (a data encoder's FT8, FT4, WSPR, RTTY): no peaks to keep headroom for, so it goes out
    /// just under full scale (`CE_HEADROOM`, the ALC's ceiling at `CE_CEILING`) rather than 1.5 dB down: the
    /// radio's full power. Not for anything whose envelope moves (voice, a two-tone test, PSK).
    pub constant_envelope: bool,
    /// The input's DC block (a 20 Hz high-pass). Off only for a data signal sent through FM: a modem that keys the
    /// carrier's frequency straight from its bits (9600 baud's scrambled ones) has its spectrum down to nearly nothing,
    /// and the block's phase below 100 Hz would sway its eye.
    pub dc_block: bool,
}

/// The deepest clipping a voice profile has in AM and FM, dB, and FM's highest audio in one.
pub const AMFM_CLIP_DB: f32 = 3.0;
pub const FM_TOP_HZ: f32 = 3_000.0;

/// The built-in TX profiles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Full,
    Essb,
    Ragchew,
    Dx,
    Contest,
    Data,
}

impl Profile {
    pub const ALL: [Profile; 6] =
        [Profile::Full, Profile::Essb, Profile::Ragchew, Profile::Dx, Profile::Contest, Profile::Data];

    /// Whether it suits the mode: SSB every voice profile; AM all but Contest (its deep clipping has no CESSB
    /// there); FM Full, Rag-chew and DX (ESSB's 4 kHz audio overfills a 12.5 kHz channel) and Data (flat, for
    /// packet or SSTV through it); the data modes (and RADE, sent as one) Data alone.
    pub fn supports(self, mode: TxMode) -> bool {
        use Profile::*;
        match mode {
            TxMode::Usb | TxMode::Lsb => !matches!(self, Data),
            TxMode::DigU | TxMode::DigL => self == Data,
            TxMode::Am => matches!(self, Full | Essb | Ragchew | Dx),
            TxMode::Fm => matches!(self, Full | Ragchew | Dx | Data),
        }
    }

    /// The mode's own: Data in the data modes, Full otherwise.
    pub fn default_for(mode: TxMode) -> Profile {
        if mode.is_data() { Profile::Data } else { Profile::Full }
    }

    /// Itself if it suits the mode, else the mode's own.
    pub fn for_mode(self, mode: TxMode) -> Profile {
        if self.supports(mode) { self } else { Profile::default_for(mode) }
    }

    pub fn params(self, mode: TxMode) -> TxParams {
        match self {
            Profile::Full => TxParams::full(mode),
            Profile::Essb => TxParams::essb(mode),
            Profile::Ragchew => TxParams::ragchew(mode),
            Profile::Dx => TxParams::dx(mode),
            Profile::Contest => TxParams::contest(mode),
            Profile::Data => TxParams::data(mode),
        }
    }
}

/// The broadcast balance (Full's EQ, and ESSB's under its own): fitted so standard speech (ANSI S3.5's long-term
/// spectrum) comes out level from 160 Hz to 2.5 kHz within about 2 dB: the 200–500 Hz boom down 5–6 dB, the
/// presence up (+9 dB at 1.6 kHz, +15 at 2.5–3 kHz), the top rolling gently off.
pub const BROADCAST_EQ: [EqBand; 4] = [
    EqBand::peak(320.0, -6.0, 0.6),
    EqBand::peak(1_000.0, 1.5, 1.2),
    EqBand::high_shelf(1_300.0, 10.0, 0.7),
    EqBand::peak(2_800.0, 6.0, 1.0),
];

impl TxParams {
    /// Even, a broadcast voice's balance in a 3 kHz channel (50 Hz – 3.05 kHz): standard speech (the ANSI S3.5
    /// long-term spectrum) comes out with its energy level across the band, within about 2 dB from 160 Hz to 2.5 kHz:
    /// the boom of 200–500 Hz taken down, the presence brought up, a light de-esser for the "s" sounds that brings
    /// out. A voice far from standard: the voice match (`voice_eq`) first.
    pub fn full(mode: TxMode) -> TxParams {
        Self::full_as_set(mode).fitted()
    }

    fn full_as_set(mode: TxMode) -> TxParams {
        TxParams {
            mode,
            low_hz: 50.0,
            high_hz: 3_050.0,
            mic_gain_db: 0.0,
            input_nr: crate::input_nr::InputNrParams::default(),
            gate: crate::gate::GateParams::default(),
            deesser: crate::enhance::DeEsserParams { on: true, threshold_dbfs: -30.0, range_db: -6.0, hz: 3_500.0 },
            enhancer: crate::enhance::EnhancerParams::default(),
            expander: Expander {
                on: true,
                threshold_dbfs: -55.0,
                ratio: 2.0,
                range_db: -10.0,
                attack_ms: 2.0,
                hold_ms: 200.0,
                release_ms: 200.0,
                hysteresis_db: 3.0,
            },
            rotator_sections: 4,
            rotator_hz: 338.0,
            prefilter_hp_hz: 35.0,
            prefilter_lp_hz: 3_400.0,
            prefilter_hp_order: 4,
            prefilter_lp_order: 4,
            eq_on: true,
            eq_graphic: false,
            eq: BROADCAST_EQ.to_vec(),
            voice_eq: Vec::new(),
            // (18 dB: the EQ takes the voice's loudest part, 200–500 Hz, down 5–6 dB, which a quiet mic needs back)
            leveller: Leveller {
                on: true,
                target_dbfs: -6.0,
                max_gain_db: 18.0,
                decay_ms: 1_000.0,
                freeze_dbfs: -50.0,
            },
            compressor: Compressor {
                on: true,
                threshold_dbfs: -12.0,
                ratio: 2.0,
                knee_db: 6.0,
                attack_ms: 10.0,
                release_ms: 250.0,
            },
            clip_db: Some(2.0),
            cessb: true,
            alc_release_ms: 100.0,
            post_gain_db: 0.0,
            am_carrier: 0.5,
            fm_deviation_hz: 2_500.0,
            fm_preemphasis: true,
            fm_ctcss_hz: 0.0,
            cfc: crate::cfc::CfcSpec::default(),
            peak_leveller: true,
            constant_envelope: false,
            dc_block: true,
        }
    }

    /// Talk power: narrower, less bottom end, denser.
    pub fn dx(mode: TxMode) -> TxParams {
        Self::dx_as_set(mode).fitted()
    }

    fn dx_as_set(mode: TxMode) -> TxParams {
        TxParams {
            low_hz: 300.0,
            high_hz: 2_700.0,
            expander: Expander {
                on: true,
                threshold_dbfs: -50.0,
                ratio: 3.0,
                range_db: -18.0,
                attack_ms: 1.0,
                hold_ms: 150.0,
                release_ms: 120.0,
                hysteresis_db: 3.0,
            },
            rotator_sections: 8,
            prefilter_hp_hz: 220.0,
            prefilter_lp_hz: 3_000.0,
            prefilter_hp_order: 4,
            prefilter_lp_order: 4,
            eq: vec![
                EqBand::low_shelf(300.0, -2.0, 0.7),
                EqBand::peak(500.0, -3.0, 1.0),
                EqBand::peak(1_000.0, 0.0, 1.0),
                EqBand::peak(1_800.0, 3.0, 0.9),
                EqBand::peak(2_400.0, 5.0, 1.2),
                EqBand::high_shelf(5_000.0, 0.0, 0.7),
            ],
            leveller: Leveller { on: true, target_dbfs: -6.0, max_gain_db: 15.0, decay_ms: 500.0, freeze_dbfs: -50.0 },
            compressor: Compressor {
                on: true,
                threshold_dbfs: -22.0,
                ratio: 4.0,
                knee_db: 6.0,
                attack_ms: 3.0,
                release_ms: 120.0,
            },
            clip_db: Some(8.0),
            ..TxParams::full(mode)
        }
    }

    /// eSSB, "full and phat": 50 Hz to 4 kHz (the eSSB "Medium-1" class) with the broadcast rack's sound: Full's
    /// even balance with the bottom end up (a shelf and the bass enhancer holding the lows dense) and air on top, a
    /// touch of exciter, a de-esser for the "s" sounds, and heavy but clean compression (a high-gain leveller and a
    /// 4:1 compressor; the clipper only shaving peaks).
    pub fn essb(mode: TxMode) -> TxParams {
        Self::essb_as_set(mode).fitted()
    }

    fn essb_as_set(mode: TxMode) -> TxParams {
        TxParams {
            low_hz: 50.0,
            high_hz: 4_000.0,
            expander: Expander {
                on: true,
                threshold_dbfs: -50.0,
                ratio: 2.0,
                range_db: -12.0,
                attack_ms: 2.0,
                hold_ms: 200.0,
                release_ms: 200.0,
                hysteresis_db: 3.0,
            },
            rotator_sections: 4,
            prefilter_hp_hz: 40.0,
            prefilter_lp_hz: 4_400.0,
            prefilter_hp_order: 4,
            prefilter_lp_order: 4,
            eq: [&BROADCAST_EQ[..], &[EqBand::low_shelf(100.0, 5.0, 0.7), EqBand::high_shelf(3_500.0, 3.0, 0.7)]]
                .concat(),
            deesser: crate::enhance::DeEsserParams { on: true, threshold_dbfs: -32.0, range_db: -8.0, hz: 3_000.0 },
            enhancer: crate::enhance::EnhancerParams {
                bass_on: true,
                bass_hz: 120.0,
                bass_db: 3.0,
                exciter_on: true,
                exciter_hz: 1_800.0,
                exciter_pct: 25.0,
            },
            leveller: Leveller { on: true, target_dbfs: -6.0, max_gain_db: 15.0, decay_ms: 300.0, freeze_dbfs: -50.0 },
            compressor: Compressor {
                on: true,
                threshold_dbfs: -26.0,
                ratio: 4.0,
                knee_db: 8.0,
                attack_ms: 5.0,
                release_ms: 180.0,
            },
            // Density for its average power (measured on speech: 3.6 dB over no post gain, louder than DX): a few dB
            // of CESSB clipping on the envelope's peaks, and the finished audio driven 6 dB into a quicker ALC.
            clip_db: Some(4.0),
            post_gain_db: 6.0,
            alc_release_ms: 40.0,
            ..TxParams::full(mode)
        }
    }

    /// Rag-chew: the standard 2.9 kHz SSB channel (100 Hz – 2.9 kHz) with Full's broadcast balance (standard speech
    /// level across it) and moderate compression: the everyday sound.
    pub fn ragchew(mode: TxMode) -> TxParams {
        Self::ragchew_as_set(mode).fitted()
    }

    fn ragchew_as_set(mode: TxMode) -> TxParams {
        TxParams {
            low_hz: 100.0,
            high_hz: 2_900.0,
            prefilter_hp_hz: 70.0,
            prefilter_lp_hz: 3_200.0,
            prefilter_hp_order: 4,
            prefilter_lp_order: 4,
            eq: BROADCAST_EQ.to_vec(),
            leveller: Leveller { on: true, target_dbfs: -6.0, max_gain_db: 18.0, decay_ms: 700.0, freeze_dbfs: -50.0 },
            compressor: Compressor {
                on: true,
                threshold_dbfs: -18.0,
                ratio: 3.0,
                knee_db: 6.0,
                attack_ms: 8.0,
                release_ms: 200.0,
            },
            clip_db: Some(3.0),
            ..TxParams::full(mode)
        }
    }

    /// Contest: the most talk power in the least bandwidth (350 Hz – 2.5 kHz): the lows gone, the 1.7–2.2 kHz
    /// intelligibility band forward, hard compression and deep clipping (CESSB keeps the peaks in), the de-esser
    /// against the hiss that brings, and the exciter for bite.
    pub fn contest(mode: TxMode) -> TxParams {
        Self::contest_as_set(mode).fitted()
    }

    fn contest_as_set(mode: TxMode) -> TxParams {
        TxParams {
            low_hz: 350.0,
            high_hz: 2_500.0,
            expander: Expander {
                on: true,
                threshold_dbfs: -45.0,
                ratio: 3.0,
                range_db: -20.0,
                attack_ms: 1.0,
                hold_ms: 150.0,
                release_ms: 120.0,
                hysteresis_db: 3.0,
            },
            rotator_sections: 8,
            prefilter_hp_hz: 300.0,
            prefilter_lp_hz: 2_700.0,
            prefilter_hp_order: 4,
            prefilter_lp_order: 4,
            eq: vec![
                EqBand::low_shelf(350.0, -3.0, 0.7),
                EqBand::peak(600.0, -3.0, 1.0),
                EqBand::peak(1_000.0, 0.0, 1.0),
                EqBand::peak(1_700.0, 4.0, 0.9),
                EqBand::peak(2_200.0, 6.0, 1.2),
                EqBand::high_shelf(4_000.0, 0.0, 0.7),
            ],
            deesser: crate::enhance::DeEsserParams { on: true, threshold_dbfs: -30.0, range_db: -6.0, hz: 2_000.0 },
            enhancer: crate::enhance::EnhancerParams {
                exciter_on: true,
                exciter_hz: 1_200.0,
                exciter_pct: 30.0,
                ..Default::default()
            },
            leveller: Leveller { on: true, target_dbfs: -6.0, max_gain_db: 14.0, decay_ms: 400.0, freeze_dbfs: -50.0 },
            compressor: Compressor {
                on: true,
                threshold_dbfs: -26.0,
                ratio: 6.0,
                knee_db: 4.0,
                attack_ms: 2.0,
                release_ms: 100.0,
            },
            clip_db: Some(12.0),
            ..TxParams::full(mode)
        }
    }

    /// A voice profile fitted to AM and FM (SSB as it is): there the clipper is a plain audio clipper ahead of the
    /// modulator (no CESSB or peak leveller to keep it clean), so at most 3 dB of it; FM's audio to 3 kHz at most
    /// (the 12.5 kHz channel, with its 2.5 kHz deviation, by Carson's rule).
    pub fn fitted(mut self) -> TxParams {
        if matches!(self.mode, TxMode::Am | TxMode::Fm) {
            self.clip_db = self.clip_db.map(|c| c.min(AMFM_CLIP_DB));
        }
        if self.mode == TxMode::Fm {
            self.high_hz = self.high_hz.min(FM_TOP_HZ);
        }
        self
    }

    /// Data modes: flat, every process off; the ALC only as a safety net.
    pub fn data(mode: TxMode) -> TxParams {
        let mut p = TxParams::full(mode);
        p.low_hz = 100.0;
        p.high_hz = 3_000.0;
        p.expander.on = false;
        p.input_nr.on = false;
        p.gate.on = false;
        p.deesser.on = false;
        p.enhancer.bass_on = false;
        p.enhancer.exciter_on = false;
        p.rotator_sections = 0;
        p.prefilter_hp_hz = 0.0;
        p.prefilter_lp_hz = 0.0;
        p.eq_on = false;
        p.leveller.on = false;
        p.compressor.on = false;
        p.clip_db = None;
        p.cessb = false;
        p.alc_release_ms = 500.0;
        p
    }

    /// The final band-pass's edges (bp2, after the modulator, Hz from the carrier): SSB the sideband, AM ± the
    /// audio's top; FM ± the deviation plus the audio's top (Carson's rule), its sidebands all passed: cut to the
    /// audio's top, the outer ones went and the deviation came out over its setting (by up to 8%, depending on
    /// where they fell on the filter's edge).
    pub fn emission_edges(&self) -> (f32, f32) {
        let (lo, hi) = self.clamped();
        match self.mode {
            TxMode::Fm => {
                let w = hi + self.fm_deviation_hz.clamp(500.0, 5_000.0);
                (-w, w)
            }
            TxMode::Am => (-hi, hi),
            m if m.lower() => (-hi, -lo),
            _ => (lo, hi),
        }
    }

    /// The edges actually used: SSB up to 6 kHz, at least 50 Hz wide; AM/FM audio to 10 kHz.
    pub fn clamped(&self) -> (f32, f32) {
        if self.mode.is_ssb() {
            let lo = self.low_hz.clamp(30.0, 5_950.0);
            (lo, self.high_hz.clamp(lo + 50.0, 6_000.0))
        } else {
            (0.0, self.high_hz.clamp(1_000.0, 10_000.0))
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Meters (per block)

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TxMeters {
    /// Mic peak after the mic gain, dBFS.
    pub mic_dbfs: f32,
    /// The noise gate: its detector's loudest level (dBFS), its deepest gain (dB, ≤ 0), open at any point.
    pub gate_dbfs: f32,
    pub gate_db: f32,
    pub gate_open: bool,
    /// Input NR: its deepest reduction (dB, ≤ 0: the energy it took out) and its highest probability of voice (0..1).
    pub nr_db: f32,
    pub nr_voice: f32,
    /// Peak after the EQ, dBFS.
    pub eq_dbfs: f32,
    /// The de-esser's deepest cut (dB, ≤ 0); the bass enhancer's lift of the bass band (dB, ≥ 0); the exciter's
    /// added harmonics, peak dBFS.
    pub deesser_db: f32,
    pub bass_db: f32,
    pub exciter_dbfs: f32,
    /// The levels the expander, the de-esser (its "s" band) and the compressor hold against their thresholds: the
    /// loudest, dBFS (−120 while they're off).
    pub expander_dbfs: f32,
    pub deesser_dbfs: f32,
    pub compressor_dbfs: f32,
    /// Expander reduction (≤ 0), leveller gain (over 0 raising, under it turning down), compressor reduction (≤ 0), dB.
    pub expander_db: f32,
    pub leveller_db: f32,
    pub compressor_db: f32,
    /// The CFC's boost over the voice's loud bins, dB (0 off).
    pub cfc_db: f32,
    /// The envelope's peak above the clip level, dB (how deep the clipper cut).
    pub clip_db: f32,
    /// The peak leveller's gain (SSB voice), dB.
    pub peak_lev_db: f32,
    /// ALC reduction (≤ 0), dB.
    pub alc_db: f32,
    /// Output peak |I + jQ|, dBFS.
    pub out_dbfs: f32,
    /// The output's mean power |I + jQ|² (1 full scale) over `blocks` of them: the talk power.
    pub out_pow: f32,
    pub blocks: u32,
    /// AM and FM: the audio's peak into the modulator (after its clipper, with the CTCSS tone), 0..1; else 0.
    pub modulation: f32,
    /// Samples the hard clamp behind the ALC touched (should stay 0).
    pub clamps: u32,
}

impl TxMeters {
    /// Another block's meters into these: the levels' highest, the gain reductions' deepest, the gains' highest.
    pub fn merge(&mut self, o: &TxMeters) {
        let hi = |a: &mut f32, b: f32| *a = a.max(b);
        let lo = |a: &mut f32, b: f32| *a = a.min(b);
        hi(&mut self.mic_dbfs, o.mic_dbfs);
        hi(&mut self.gate_dbfs, o.gate_dbfs);
        lo(&mut self.gate_db, o.gate_db);
        self.gate_open |= o.gate_open;
        lo(&mut self.nr_db, o.nr_db);
        hi(&mut self.nr_voice, o.nr_voice);
        hi(&mut self.eq_dbfs, o.eq_dbfs);
        lo(&mut self.deesser_db, o.deesser_db);
        hi(&mut self.bass_db, o.bass_db);
        hi(&mut self.exciter_dbfs, o.exciter_dbfs);
        lo(&mut self.expander_db, o.expander_db);
        hi(&mut self.leveller_db, o.leveller_db);
        lo(&mut self.compressor_db, o.compressor_db);
        hi(&mut self.cfc_db, o.cfc_db);
        hi(&mut self.clip_db, o.clip_db);
        hi(&mut self.peak_lev_db, o.peak_lev_db);
        lo(&mut self.alc_db, o.alc_db);
        hi(&mut self.out_dbfs, o.out_dbfs);
        hi(&mut self.expander_dbfs, o.expander_dbfs);
        hi(&mut self.deesser_dbfs, o.deesser_dbfs);
        hi(&mut self.compressor_dbfs, o.compressor_dbfs);
        hi(&mut self.modulation, o.modulation);
        let n = self.blocks + o.blocks;
        if n > 0 {
            self.out_pow = (self.out_pow * self.blocks as f32 + o.out_pow * o.blocks as f32) / n as f32;
            self.blocks = n;
        }
        self.clamps += o.clamps;
    }
}

// ---------------------------------------------------------------------------------------------------------------
/// The leveller's constants, from its settings.
pub struct LevelCoefs {
    on: bool,
    att: f32,
    dec: f32,
    target: f32,
    max: f32,
    freeze: f32,
}

impl LevelCoefs {
    pub fn of(lv: &Leveller) -> LevelCoefs {
        LevelCoefs {
            on: lv.on,
            att: coef(0.001),
            dec: coef(lv.decay_ms.max(10.0) / 1000.0),
            target: undb(lv.target_dbfs),
            max: undb(lv.max_gain_db.clamp(0.0, 20.0)),
            freeze: undb(lv.freeze_dbfs),
        }
    }
}

/// The leveller (48 kHz): a look-ahead envelope, gain = target / envelope, held below the freeze level; off, only
/// the look-ahead's delay. The voice chain's, and RADE's before its encoder.
pub struct LevelStage {
    delay: VecDeque<f32>,
    env: f32,
    /// The gain now (1 to the most allowed).
    pub gain: f32,
}

impl Default for LevelStage {
    fn default() -> Self {
        Self::new()
    }
}

impl LevelStage {
    pub fn new() -> LevelStage {
        LevelStage { delay: VecDeque::from(vec![0.0; LEV_LOOK]), env: 0.0, gain: 1.0 }
    }

    pub fn run(&mut self, x: f32, k: &LevelCoefs) -> f32 {
        self.delay.push_back(x);
        let y = self.delay.pop_front().unwrap_or(0.0);
        if !k.on {
            return y;
        }
        let a = x.abs();
        self.env += if a > self.env { k.att } else { k.dec } * (a - self.env);
        if self.env > k.freeze {
            self.gain = (k.target / self.env.max(1e-6)).min(k.max);
        }
        y * self.gain
    }
}

// The chain

struct Dyn {
    // expander
    det_hp: Biquad,
    det_lp: Biquad,
    det_ms: f32,
    exp_open: bool,
    exp_hold: f32,
    exp_gain_db: f32,
    lev: LevelStage,
    // compressor: a sliding maximum of the (levelled) input over the look-ahead (monotonic deque of (index, |x|))
    comp_env_db: f32,
    comp_max: VecDeque<(u64, f32)>,
    comp_n: u64,
}

struct Alc {
    delay: VecDeque<Complex32>,
    /// Sliding minimum of the per-sample limit (monotonic deque of (index, value)).
    mins: VecDeque<(u64, f32)>,
    avg: VecDeque<f32>,
    avg_sum: f64,
    n: u64,
    gain: f32,
    look: usize,
}

impl Alc {
    fn new(look: usize) -> Alc {
        Alc {
            delay: VecDeque::from(vec![Complex32::default(); look]),
            mins: VecDeque::new(),
            avg: VecDeque::from(vec![1.0; look + 1]),
            avg_sum: (look + 1) as f64,
            n: 0,
            gain: 1.0,
            look,
        }
    }
    /// One sample: returns the delayed sample times the gain. A peak's limit has reached the gain by the time it
    /// leaves the delay: the minimum over the next look+1 samples, averaged over look+1, so no sample passes.
    #[inline]
    fn run(&mut self, z: Complex32, ceiling: f32, release: f32) -> Complex32 {
        let m = z.norm();
        let r = if m > ceiling { ceiling / m } else { 1.0 };
        let i = self.n;
        self.n += 1;
        while self.mins.back().is_some_and(|&(_, v)| v >= r) {
            self.mins.pop_back();
        }
        self.mins.push_back((i, r));
        while self.mins.front().is_some_and(|&(j, _)| j + (self.look as u64) < i) {
            self.mins.pop_front();
        }
        let mn = self.mins.front().map(|&(_, v)| v).unwrap_or(1.0);
        self.avg_sum += mn as f64 - self.avg.pop_front().unwrap_or(1.0) as f64;
        self.avg.push_back(mn);
        let target = (self.avg_sum / (self.look + 1) as f64) as f32;
        self.gain = if target < self.gain { target } else { self.gain + (target - self.gain) * release };
        self.delay.push_back(z);
        self.delay.pop_front().unwrap_or_default() * self.gain
    }
}

pub struct TxChain {
    p: TxParams,
    // audio stages
    dc: Biquad,
    inr: crate::input_nr::InputNr,
    gate: crate::gate::Gate,
    deesser: crate::enhance::DeEsser,
    enhancer: crate::enhance::Enhancer,
    rot: Vec<(f32, f32, f32)>, // (a, x1, y1) per section
    rot_a: f32,
    pre: Vec<Biquad>,
    /// The microphone's correction, then the profile's EQ.
    veq: Vec<Biquad>,
    eq: Vec<Biquad>,
    dynamics: Dyn,
    /// The peak leveller: its envelope (the syllables' peaks, dBFS) and its gain (kept from one over to the next).
    pl_env_db: f32,
    pl_gain: f32,
    // complex stages
    bp0: FftFir,
    bp1: FftFir,
    bp2: FftFir,
    cessb: VecDeque<Complex32>,
    alc: Alc,
    fm_phase: f32,
    cfc: crate::cfc::Cfc,
    emph: Biquad,
    fm_hp: [Biquad; 2],
    ctcss_phase: f32,
    audio: Vec<f32>,
    z: Vec<Complex32>,
    /// Over ramps: samples into the over, and the end ramp's position (None: not ending).
    ramp_in: usize,
    ramp_out: Option<usize>,
    /// "Match my voice": the measurement under way, the last one's result and how many have finished.
    vm: Option<Box<crate::voicematch::Meter>>,
    vm_result: Option<[f32; 10]>,
    vm_done: u32,
    /// What comes in is the microphone (not a test signal): only that is measured, and only that has its noise
    /// taken out (a test tone is steady: noise, to Input NR).
    vm_mic: bool,
}

/// Where "match my voice" is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VoiceMatchState {
    pub running: bool,
    /// Seconds of speech gathered, and wanted.
    pub speech_s: f32,
    pub need_s: f32,
    /// The last finished measurement's correction (dB at `eq::GRAPHIC_HZ`), and how many have finished: a page
    /// tells a new result from one it has seen by the count.
    pub gains: Option<[f32; 10]>,
    pub done: u32,
}

const BP0_TAPS: usize = 481;
const BP1_TAPS: usize = 961;
const BP2_TAPS: usize = 1_921;
const KAISER_70: f64 = 6.76;
pub const RAMP: usize = 240; // 5 ms
const ALC_LOOK: usize = 144; // 3 ms
const ALC_CEILING: f32 = 0.977; // −0.2 dBFS: the look-ahead lets nothing past it, so it can sit at full scale
const HEADROOM: f32 = 0.841; // −1.5 dB (data that isn't a constant envelope: PSK and the like, at the level sent)
/// The peak leveller (SSB voice): it brings the syllables' peaks to the ALC's ceiling. Its gain's range; how fast it
/// rises when the peaks fall (dB a block: 6 dB/s); a block this far under its envelope is a pause (the gain holds).
const PL_MAX_DB: f32 = 15.0;
const PL_MIN_DB: f32 = -6.0;
const PL_RELEASE_DB: f32 = 0.12;
const PL_PAUSE_DB: f32 = 24.0;
/// AM's peak (its envelope's crest, carrier and full modulation): at the ALC's ceiling too.
const AM_PEAK: f32 = 0.966; // −0.3 dBFS
const CE_HEADROOM: f32 = 0.944; // −0.5 dB: the band-pass's overshoot as a tone starts or shifts stays under the ceiling
const CE_CEILING: f32 = 0.989; // −0.1 dBFS
const LEV_LOOK: usize = 480; // 10 ms: the leveller's and the compressor's look-ahead

impl TxChain {
    pub fn new(p: TxParams) -> TxChain {
        let mut c = TxChain {
            pl_env_db: 20.0 * ALC_CEILING.log10(),
            pl_gain: 1.0,
            dc: Biquad::highpass(20.0, std::f32::consts::FRAC_1_SQRT_2),
            inr: crate::input_nr::InputNr::starting(p.input_nr.on && !p.mode.is_data()),
            gate: crate::gate::Gate::new(&p.gate),
            deesser: crate::enhance::DeEsser::new(),
            enhancer: crate::enhance::Enhancer::new(),
            rot: Vec::new(),
            rot_a: 0.0,
            pre: Vec::new(),
            veq: Vec::new(),
            eq: Vec::new(),
            dynamics: Dyn {
                det_hp: Biquad::highpass(300.0, std::f32::consts::FRAC_1_SQRT_2),
                det_lp: Biquad::lowpass(3_000.0, std::f32::consts::FRAC_1_SQRT_2),
                det_ms: 0.0,
                exp_open: false,
                exp_hold: 0.0,
                exp_gain_db: 0.0,
                lev: LevelStage::new(),
                comp_env_db: -120.0,
                comp_max: VecDeque::new(),
                comp_n: 0,
            },
            bp0: FftFir::new(vec![Complex32::default(); BP0_TAPS]),
            bp1: FftFir::new(vec![Complex32::default(); BP1_TAPS]),
            bp2: FftFir::new(vec![Complex32::default(); BP2_TAPS]),
            cessb: VecDeque::new(),
            alc: Alc::new(ALC_LOOK),
            fm_phase: 0.0,
            cfc: crate::cfc::Cfc::new(RATE),
            emph: Biquad::unity(),
            fm_hp: [Biquad::unity(); 2],
            ctcss_phase: 0.0,
            audio: vec![0.0; BLOCK],
            z: vec![Complex32::default(); BLOCK],
            ramp_in: 0,
            ramp_out: None,
            vm: None,
            vm_result: None,
            vm_done: 0,
            vm_mic: true,
            p: p.clone(),
        };
        c.configure(p);
        c
    }

    pub fn params(&self) -> &TxParams {
        &self.p
    }

    /// New settings, applied at the next block (filters keep their state).
    pub fn configure(&mut self, p: TxParams) {
        let (lo, hi) = p.clamped();
        // Band-passes: SSB from lo to hi (mirrored for LSB); AM/FM a symmetric low-pass of the audio width.
        let (flo, fhi) = if p.mode.is_ssb() { if p.mode.lower() { (-hi, -lo) } else { (lo, hi) } } else { (-hi, hi) };
        // bp0 turns real audio into the analytic signal: gain 2 for SSB (a real tone's positive half carries half).
        let g0 = if p.mode.is_ssb() { 2.0 } else { 1.0 };
        self.bp0.set_taps(&bandpass_taps(flo, fhi, BP0_TAPS, KAISER_70, g0));
        self.bp1.set_taps(&bandpass_taps(flo, fhi, BP1_TAPS, KAISER_70, 1.0));
        let (f2lo, f2hi) = p.emission_edges();
        self.bp2.set_taps(&bandpass_taps(f2lo, f2hi, BP2_TAPS, KAISER_70, 1.0));
        // Phase rotator: first-order all-passes.
        let g = (PI * p.rotator_hz.clamp(50.0, 2_000.0) / RATE).tan();
        self.rot_a = (g - 1.0) / (g + 1.0);
        self.rot.resize(p.rotator_sections.min(16) as usize, (0.0, 0.0, 0.0));
        retune_all(&mut self.pre, prefilter(&p));
        self.cfc.configure(&p.cfc);
        self.emph.retune(if p.fm_preemphasis {
            Biquad::emphasis(300.0, 3_000.0, RATE, false)
        } else {
            Biquad::unity()
        });
        let q = butterworth_q(4);
        for (b, q) in self.fm_hp.iter_mut().zip(q) {
            b.retune(if p.fm_ctcss_hz > 0.0 { Biquad::highpass(300.0, q) } else { Biquad::unity() });
        }
        let eq = if p.eq_on {
            let bands = if p.eq_graphic {
                crate::eq::graphic(&p.eq.iter().map(|b| b.gain_db).collect::<Vec<_>>())
            } else {
                crate::eq::clamp_bands(&p.eq)
            };
            bands.iter().map(|b| b.biquad(RATE)).collect()
        } else {
            vec![]
        };
        // Same shape: keep the state (no click); otherwise rebuild.
        retune_all(&mut self.eq, eq);
        let veq = if p.voice_eq.len() == crate::eq::GRAPHIC_HZ.len() && !p.mode.is_data() {
            crate::eq::graphic(&p.voice_eq).iter().map(|b| b.biquad(RATE)).collect()
        } else {
            vec![]
        };
        retune_all(&mut self.veq, veq);
        self.p = p;
    }

    /// Input NR wanted: on, a voice mode, the microphone. (The delay reported follows this, not the stage's state
    /// before its next block: a data transmission's timing is set from it before the first.)
    fn inr_active(&self) -> bool {
        self.p.input_nr.on && !self.p.mode.is_data() && self.vm_mic
    }

    fn cfc_on(&self) -> bool {
        self.p.cfc.on && !self.p.mode.is_data()
    }

    /// What the CFC does at each of its meter's frequencies, dB (`cfc::GAIN_LO`..`GAIN_HI`); none while it's off.
    pub fn cfc_gains_db(&self) -> Option<[f32; crate::cfc::GAINS]> {
        self.cfc_on().then(|| self.cfc.gains_db())
    }

    /// Total delay, samples (filters, leveller and ALC look-ahead).
    pub fn delay(&self) -> usize {
        crate::input_nr::InputNr::delay_for(self.inr_active())
            + self.gate.delay()
            + self.bp0.delay()
            + self.bp1.delay()
            + self.bp2.delay()
            + LEV_LOOK
            + ALC_LOOK
            + 2
            + if self.cfc_on() { self.cfc.delay() } else { 0 }
    }

    /// Start of an over: clear every state and ramp in (the peak leveller's gain kept: the voice is the same; and
    /// Input NR's, which knows the room: the last over's flush was silence, which leaves it alone).
    pub fn start(&mut self) {
        let p = self.p.clone();
        let (env, gain) = (self.pl_env_db, self.pl_gain);
        let vm = (self.vm.take(), self.vm_result, self.vm_done, self.vm_mic);
        let inr = std::mem::take(&mut self.inr);
        *self = TxChain::new(p);
        self.inr = inr;
        (self.pl_env_db, self.pl_gain) = (env, gain);
        (self.vm, self.vm_result, self.vm_done, self.vm_mic) = vm;
    }

    /// Start measuring the voice afresh ("match my voice"): the microphone's audio in voice modes, on the air or
    /// rehearsing, until it has enough speech. Only when the operator asks.
    pub fn voice_match_start(&mut self) {
        self.vm = Some(Box::new(crate::voicematch::Meter::new()));
        self.vm_result = None;
    }

    pub fn voice_match_cancel(&mut self) {
        self.vm = None;
    }

    /// Whether what's coming in is the microphone: a test signal through the chain isn't anyone's voice.
    pub fn voice_match_mic(&mut self, mic: bool) {
        self.vm_mic = mic;
    }

    pub fn voice_match(&self) -> VoiceMatchState {
        VoiceMatchState {
            running: self.vm.is_some(),
            speech_s: self.vm.as_ref().map_or(0.0, |m| m.speech_s()),
            need_s: crate::voicematch::NEED_S,
            gains: self.vm_result,
            done: self.vm_done,
        }
    }

    /// Begin the end of an over: the next RAMP samples fall to zero (feed silence through `delay()` first so
    /// the filters' tails go out).
    pub fn end(&mut self) {
        self.ramp_out = Some(0);
    }

    pub fn ended(&self) -> bool {
        self.ramp_out.is_some_and(|r| r >= RAMP)
    }

    /// The frequency response of the audio stages (pre-filter, the voice's correction and EQ), dB, for the client's curve.
    pub fn audio_response_db(&self, f: f32) -> f32 {
        self.pre.iter().chain(self.veq.iter()).chain(self.eq.iter()).map(|b| b.response_db(f)).sum()
    }

    /// One 20 ms block of mic audio (−1..1) to I/Q.
    pub fn process(&mut self, mic: &[f32], out: &mut Vec<Complex32>) -> TxMeters {
        assert_eq!(mic.len(), BLOCK);
        let p = self.p.clone();
        let p = &p;
        let mut m = TxMeters {
            expander_dbfs: -120.0,
            deesser_dbfs: -120.0,
            compressor_dbfs: -120.0,
            blocks: 1,
            ..Default::default()
        };
        let mic_g = undb(p.mic_gain_db.clamp(-20.0, 40.0));
        let data = p.mode.is_data();
        // 0, 2: DC block, mic gain.
        let mut peak = 0f32;
        for (a, &x) in self.audio.iter_mut().zip(mic) {
            *a = if p.dc_block { self.dc.run(x) } else { x } * mic_g;
            peak = peak.max(a.abs());
        }
        // 2: "match my voice" hears the microphone as it comes, before anything shapes it.
        if !data
            && self.vm_mic
            && let Some(vm) = self.vm.as_mut()
        {
            vm.push(&self.audio);
            if vm.done() {
                self.vm_result = vm.gains_db();
                self.vm_done += 1;
                self.vm = None;
            }
        }
        // 2a: Input NR (voice modes, the microphone only).
        let active = self.inr_active();
        let n = self.inr.process(&mut self.audio, &p.input_nr, active);
        (m.nr_db, m.nr_voice) = (n.reduction_db, n.voice);
        // 2b: the noise gate (not in data modes: the audio goes out as it comes).
        let gp = if data { crate::gate::GateParams { on: false, ..p.gate } } else { p.gate };
        let g = self.gate.process(&mut self.audio, &gp);
        (m.gate_dbfs, m.gate_db, m.gate_open) = (g.level_dbfs, g.gain_db, g.open);
        // 4, 5, 6, 6b: rotator, pre-filter, EQ; de-esser (its side-chain the voice before the pre-filter), bass
        // enhancer, exciter.
        let (mut eq_pk, mut des, mut bass, mut exc) = (0f32, 0f32, 0f32, 0f32);
        for i in 0..BLOCK {
            let mut v = self.audio[i];
            let side = v;
            if !data {
                for s in self.rot.iter_mut() {
                    // y = a·x + x1 − a·y1
                    let y = self.rot_a * v + s.1 - self.rot_a * s.2;
                    s.1 = v;
                    s.2 = y;
                    v = y;
                }
                for b in self.pre.iter_mut() {
                    v = b.run(v);
                }
                for b in self.veq.iter_mut() {
                    v = b.run(v);
                }
                for b in self.eq.iter_mut() {
                    v = b.run(v);
                }
                eq_pk = eq_pk.max(v.abs());
                v = self.deesser.run(side, v, &p.deesser);
                des = des.min(self.deesser.gain_db);
                if p.deesser.on {
                    m.deesser_dbfs = m.deesser_dbfs.max(self.deesser.level_dbfs);
                }
                let e = self.enhancer.run(v, &p.enhancer);
                bass = bass.max(self.enhancer.bass_lift_db);
                exc = exc.max(self.enhancer.exciter_level);
                v = e;
            }
            self.audio[i] = v;
        }
        m.mic_dbfs = db(peak);
        (m.eq_dbfs, m.deesser_db, m.bass_db, m.exciter_dbfs) =
            (if data { -120.0 } else { db(eq_pk) }, des, bass, db(exc));
        if !data {
            self.dynamics(&mut m);
            if self.cfc_on() {
                self.cfc.process(&mut self.audio);
                m.cfc_db = self.cfc.boost_db;
            }
        }
        // To complex.
        let (z, audio) = (&mut self.z, &self.audio);
        match p.mode {
            TxMode::Am | TxMode::Fm => {
                for (zi, &a) in z.iter_mut().zip(audio.iter()) {
                    *zi = Complex32::new(a, 0.0);
                }
                // Audio low-pass (symmetric), then an audio clipper and the modulator.
                self.bp0.process(z);
                self.bp1.process(z);
                // Audio peaks (−6 dBFS) driven to the clip level plus the depth, then clipped at ±1 (the low-pass
                // after the modulator takes the harmonics' sidebands).
                let drive = undb(6.0 + p.clip_db.unwrap_or(0.0).clamp(0.0, 15.0));
                let fm = p.mode == TxMode::Fm;
                let mut env = 0f32;
                for zi in z.iter_mut() {
                    let mut a = zi.re;
                    if fm {
                        // (Before the clipper, so the clipper holds the deviation whatever the emphasis adds.)
                        for b in self.fm_hp.iter_mut() {
                            a = b.run(a);
                        }
                        a = self.emph.run(a);
                    }
                    let a = a * drive;
                    env = env.max(a.abs());
                    zi.re = a.clamp(-1.0, 1.0);
                    zi.im = 0.0;
                }
                m.clip_db = db(env).max(0.0);
                if fm && p.fm_ctcss_hz > 0.0 {
                    // The tone at 15% of the deviation, the voice in the other 85%: the peak stays at full deviation.
                    let w = 2.0 * PI * p.fm_ctcss_hz.clamp(60.0, 260.0) / RATE;
                    for zi in z.iter_mut() {
                        self.ctcss_phase = (self.ctcss_phase + w) % (2.0 * PI);
                        zi.re = 0.85 * zi.re + 0.15 * self.ctcss_phase.sin();
                    }
                }
                m.modulation = z.iter().map(|v| v.re.abs()).fold(0f32, f32::max);
                if p.mode == TxMode::Am {
                    // Carrier c plus (1 − c)·audio: at c = 0.5, full modulation reaches 0 and the peak 1.
                    let c = p.am_carrier.clamp(0.25, 0.5);
                    for zi in z.iter_mut() {
                        *zi = Complex32::new(c + (1.0 - c) * zi.re, 0.0);
                    }
                } else {
                    let k = 2.0 * PI * p.fm_deviation_hz.clamp(500.0, 5_000.0) / RATE;
                    for zi in z.iter_mut() {
                        self.fm_phase = (self.fm_phase + k * zi.re.clamp(-1.0, 1.0)) % (2.0 * PI);
                        *zi = Complex32::from_polar(1.0, self.fm_phase);
                    }
                }
                self.bp2.process(z);
            }
            _ => {
                for (zi, &a) in z.iter_mut().zip(audio.iter()) {
                    *zi = Complex32::new(a, 0.0);
                }
                self.bp0.process(z);
                // Into the clipper at −6 dBFS + 6 dB + depth: peaks `depth` dB over the clip level.
                let depth = p.clip_db.unwrap_or(0.0).clamp(0.0, 15.0);
                let drive = undb(6.0 + depth);
                let mut env = 0f32;
                for zi in z.iter_mut() {
                    *zi *= drive;
                    let n = zi.norm();
                    env = env.max(n);
                    if p.clip_db.is_some() && n > 1.0 {
                        *zi /= n;
                    }
                }
                m.clip_db = db(env).max(0.0);
                self.bp1.process(z);
                if p.cessb {
                    let (lo, hi) = p.clamped();
                    let bw = (hi - lo).max(500.0);
                    let mut pl = (0.3 * RATE / bw).round() as usize;
                    if pl % 2 == 0 {
                        pl += 1;
                    }
                    let pl = pl.max(3);
                    for zi in z.iter_mut() {
                        self.cessb.push_back(*zi);
                        while self.cessb.len() > pl {
                            self.cessb.pop_front();
                        }
                        let mx = self.cessb.iter().map(|v| v.norm()).fold(0f32, f32::max);
                        let c = self.cessb.get(self.cessb.len() / 2).copied().unwrap_or_default();
                        *zi = if mx > 1.0 { c / (1.0 + 1.95 * (mx - 1.0)) } else { c };
                    }
                } else {
                    // The same delay either way, so switching CESSB doesn't move the audio.
                    for zi in z.iter_mut() {
                        self.cessb.push_back(*zi);
                        while self.cessb.len() > 3 {
                            self.cessb.pop_front();
                        }
                        *zi = self.cessb.get(self.cessb.len() / 2).copied().unwrap_or_default();
                    }
                }
                self.bp2.process(z);
            }
        }
        // 13a: the peak leveller (SSB voice). Its envelope follows the blocks' peaks: up at once, down 6 dB/s while
        // there's voice, held through pauses; the gain brings it to the ceiling, moved smoothly across the block (a
        // peak it's late for, the ALC's look-ahead takes).
        let voice = p.mode.is_ssb() && !data && !p.constant_envelope;
        let (g0, g1) = if voice && p.peak_leveller {
            let pk = db(z.iter().map(|v| v.norm()).fold(0f32, f32::max));
            if pk > self.pl_env_db {
                self.pl_env_db = pk;
            } else if pk > -70.0 && pk > self.pl_env_db - PL_PAUSE_DB {
                self.pl_env_db = (self.pl_env_db - PL_RELEASE_DB).max(pk);
            }
            let g = undb((db(ALC_CEILING) - self.pl_env_db).clamp(PL_MIN_DB, PL_MAX_DB));
            let g0 = self.pl_gain;
            self.pl_gain = g;
            m.peak_lev_db = db(g);
            (g0, g)
        } else {
            (1.0, 1.0)
        };
        // 14, 15: headroom, ALC, ramps. Voice: its peaks at the ceiling (the peak leveller's), the post gain into
        // the ALC; a constant envelope (data, FM) just under it; AM's crest at it; other data at its own level.
        let rel = coef(p.alc_release_ms.max(1.0) / 1000.0);
        let post = if voice { undb(p.post_gain_db.clamp(0.0, 12.0)) } else { 1.0 };
        let fm = p.mode == TxMode::Fm;
        let (head, ceiling) = if p.constant_envelope || fm {
            (CE_HEADROOM, CE_CEILING)
        } else if voice {
            (1.0, ALC_CEILING)
        } else if p.mode == TxMode::Am {
            (AM_PEAK, ALC_CEILING)
        } else {
            (HEADROOM, ALC_CEILING)
        };
        let mut min_g = 1f32;
        let mut outp = 0f32;
        let mut pow = 0f32;
        let n = z.len().max(1) as f32;
        for (i, zi) in z.iter_mut().enumerate() {
            let lev = g0 + (g1 - g0) * (i + 1) as f32 / n;
            let mut v = self.alc.run(*zi * (head * post * lev), ceiling, rel);
            min_g = min_g.min(self.alc.gain);
            let n = v.norm();
            if n > 1.0 {
                v /= n;
                m.clamps += 1;
            }
            if self.ramp_in < RAMP {
                v *= 0.5 - 0.5 * (PI * self.ramp_in as f32 / RAMP as f32).cos();
                self.ramp_in += 1;
            }
            if let Some(r) = self.ramp_out.as_mut() {
                v *= if *r < RAMP { 0.5 + 0.5 * (PI * *r as f32 / RAMP as f32).cos() } else { 0.0 };
                *r += 1;
            }
            outp = outp.max(v.norm());
            pow += v.norm_sqr();
            out.push(v);
        }
        m.alc_db = db(min_g);
        m.out_dbfs = db(outp);
        m.out_pow = pow / n;
        m
    }

    fn dynamics(&mut self, m: &mut TxMeters) {
        let p = &self.p;
        let d = &mut self.dynamics;
        let det_a = coef(0.005);
        let (ex, lv, cp) = (p.expander, p.leveller, p.compressor);
        let (ea, er) = (coef(ex.attack_ms / 1000.0), coef(ex.release_ms / 1000.0));
        let hold = ex.hold_ms / 1000.0;
        let lk = LevelCoefs::of(&lv);
        // The attack completes within the look-ahead (a time constant of a fifth of it at most): a peak meets the gain already down,
        // so no onset overshoots into the clipper.
        let look_ms = LEV_LOOK as f32 / RATE * 1000.0;
        let (ca, cr) = (coef(cp.attack_ms.min(look_ms / 5.0) / 1000.0), coef(cp.release_ms / 1000.0));
        let ratio = cp.ratio.max(1.0);
        let s = 1.0 - 1.0 / ratio;
        let w = cp.knee_db.max(0.0);
        let curve = |x: f32| -> f32 {
            let t = cp.threshold_dbfs;
            if x < t - w / 2.0 {
                0.0
            } else if w > 0.0 && x <= t + w / 2.0 {
                -s * (x - t + w / 2.0).powi(2) / (2.0 * w)
            } else {
                -s * (x - t)
            }
        };
        // Auto make-up: the curve's reduction at −6 dBFS, so the compressor changes density, not loudness.
        let makeup = -curve(-6.0);
        let (mut exp_min, mut lev_g, mut comp_min) = (0f32, if lv.on { f32::MIN } else { 0.0 }, 0f32);
        for v in self.audio.iter_mut() {
            let mut x = *v;
            // Expander: an RMS detector on the voice band.
            if ex.on {
                let b = d.det_lp.run(d.det_hp.run(x));
                d.det_ms += det_a * (b * b - d.det_ms);
                let lvl = 10.0 * d.det_ms.max(1e-12).log10() + 3.0; // RMS to sine-peak dBFS
                m.expander_dbfs = m.expander_dbfs.max(lvl);
                if lvl >= ex.threshold_dbfs {
                    d.exp_open = true;
                    d.exp_hold = hold;
                } else if lvl < ex.threshold_dbfs - ex.hysteresis_db {
                    if d.exp_hold > 0.0 {
                        d.exp_hold -= 1.0 / RATE;
                    } else {
                        d.exp_open = false;
                    }
                }
                let want = if d.exp_open {
                    0.0
                } else {
                    ((lvl - ex.threshold_dbfs) * (ex.ratio.max(1.0) - 1.0)).clamp(ex.range_db.min(0.0), 0.0)
                };
                let a = if want > d.exp_gain_db { ea } else { er };
                d.exp_gain_db += a * (want - d.exp_gain_db);
                x *= undb(d.exp_gain_db);
                exp_min = exp_min.min(d.exp_gain_db);
            }
            // Leveller: look-ahead envelope, gain = target / envelope, held below the freeze level.
            let ahead = x; // (the sample entering the look-ahead: the compressor's detector sees it now)
            x = d.lev.run(x, &lk);
            if lv.on {
                lev_g = lev_g.max(db(d.lev.gain));
            }
            // Compressor: the look-ahead peak (sliding maximum, levelled) in dB, the soft-knee curve, auto make-up;
            // the gain applies to the delayed sample.
            if cp.on {
                let a_now = (ahead * if lv.on { d.lev.gain } else { 1.0 }).abs();
                let n = d.comp_n;
                d.comp_n += 1;
                while d.comp_max.back().is_some_and(|&(_, v)| v <= a_now) {
                    d.comp_max.pop_back();
                }
                d.comp_max.push_back((n, a_now));
                while d.comp_max.front().is_some_and(|&(i, _)| i + (LEV_LOOK as u64) < n) {
                    d.comp_max.pop_front();
                }
                let xd = db(d.comp_max.front().map_or(0.0, |&(_, v)| v));
                let a = if xd > d.comp_env_db { ca } else { cr };
                d.comp_env_db += a * (xd - d.comp_env_db);
                m.compressor_dbfs = m.compressor_dbfs.max(d.comp_env_db);
                let g = curve(d.comp_env_db);
                comp_min = comp_min.min(g);
                x *= undb(g + makeup);
            }
            *v = x;
        }
        m.expander_db = exp_min;
        m.leveller_db = lev_g;
        m.compressor_db = comp_min;
    }
}

/// The pre-filter's sections: the high-pass and the low-pass, each Butterworth of its order (off: none).
fn prefilter(p: &TxParams) -> Vec<Biquad> {
    let mut v = Vec::new();
    if p.prefilter_hp_hz > 0.0 {
        v.extend(butterworth(p.prefilter_hp_hz, p.prefilter_hp_order, true));
    }
    if p.prefilter_lp_hz > 0.0 {
        v.extend(butterworth(p.prefilter_lp_hz, p.prefilter_lp_order, false));
    }
    v
}

/// What reaches the air at each audio frequency (dB, 0 = untouched): the pre-filter's high-pass and low-pass and
/// the passband's three band-passes, as the chain runs them (the EQ apart: it has its own curve). SSB: the audio
/// as the sideband carries it (LSB mirrors it, the same); AM/FM: the audio's low-pass (FM's final band-pass is on
/// the modulated signal, wider than the audio: left out).
pub fn passband_response_db(p: &TxParams, freqs: &[f32]) -> Vec<f32> {
    let (lo, hi) = p.clamped();
    let (flo, fhi) = if p.mode.is_ssb() { (lo, hi) } else { (-hi, hi) };
    let mut firs =
        vec![bandpass_taps(flo, fhi, BP0_TAPS, KAISER_70, 1.0), bandpass_taps(flo, fhi, BP1_TAPS, KAISER_70, 1.0)];
    if p.mode != TxMode::Fm {
        firs.push(bandpass_taps(flo, fhi, BP2_TAPS, KAISER_70, 1.0));
    }
    let pre = prefilter(p);
    freqs
        .iter()
        .map(|&f| {
            let w = 2.0 * std::f64::consts::PI * f as f64 / RATE as f64;
            let fir: f32 = firs
                .iter()
                .map(|h| {
                    let mid = (h.len() - 1) as f64 / 2.0;
                    let mut acc = num_complex::Complex64::default();
                    for (k, c) in h.iter().enumerate() {
                        let t = k as f64 - mid;
                        acc += num_complex::Complex64::new(c.re as f64, c.im as f64)
                            * num_complex::Complex64::from_polar(1.0, -w * t);
                    }
                    db(acc.norm().max(1e-9) as f32)
                })
                .sum();
            let pre: f32 = pre.iter().map(|b| b.response_db(f)).sum();
            (fir + pre).max(-200.0)
        })
        .collect()
}

fn retune_all(cur: &mut Vec<Biquad>, new: Vec<Biquad>) {
    if cur.len() != new.len() {
        *cur = new;
    } else {
        for (c, n) in cur.iter_mut().zip(new) {
            c.retune(n);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(f: f32, amp: f32, n: usize) -> Vec<f32> {
        (0..n).map(|i| amp * (2.0 * PI * f * i as f32 / RATE).sin()).collect()
    }

    /// A chain for measuring with tones: Input NR off (a steady tone is noise to it; the engine's test signals go
    /// round it the same way). Its own tests turn it on.
    fn tchain(p: TxParams) -> TxChain {
        TxChain::new(TxParams { input_nr: crate::input_nr::InputNrParams { on: false, ..p.input_nr }, ..p })
    }

    fn run(p: TxParams, x: &[f32]) -> (Vec<Complex32>, Vec<TxMeters>) {
        let mut c = tchain(p);
        let mut out = Vec::new();
        let mut ms = Vec::new();
        for b in x.chunks_exact(BLOCK) {
            ms.push(c.process(b, &mut out));
        }
        (out, ms)
    }

    /// A noisy room under a voice-like signal (a pulse train through a formant, gliding in pitch, 0.6 s on and
    /// 0.4 s off) at 16-bit scale's levels / 32768.
    fn noisy_voice(n: usize) -> (Vec<f32>, Vec<f32>) {
        let mut seed = 99u32;
        let (mut y1, mut y2) = (0f32, 0f32);
        let mut phase = 0usize;
        let mut voice = vec![0f32; n];
        let mut noise = vec![0f32; n];
        for i in 0..n {
            let t = i as f32 / RATE;
            let period = (240.0 + 40.0 * (t * 2.0).sin()) as usize;
            phase = (phase + 1) % period;
            let on = (t % 1.0) < 0.6;
            let e = if on && phase == 0 { 0.4 } else { 0.0 };
            let y = e + 1.6 * y1 - 0.8 * y2;
            (y2, y1) = (y1, y);
            voice[i] = 0.25 * y;
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            noise[i] = ((seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.02;
        }
        (voice, noise)
    }

    #[test]
    fn input_nr_in_the_chain() {
        // On in every voice profile, off in data.
        for (name, p) in voice_profiles() {
            assert!(p.input_nr.on && p.input_nr.strength_pct == 100.0, "{name}");
        }
        assert!(!TxParams::data(TxMode::DigU).input_nr.on);
        // The noise between words comes down, the meter says so, and it hears the voice.
        let (v, nz) = noisy_voice(4 * 48_000);
        let x: Vec<f32> = v.iter().zip(&nz).map(|(a, b)| a + b).collect();
        let p = TxParams::full(TxMode::Usb);
        let mut c = TxChain::new(p.clone());
        let mut out = Vec::new();
        let ms: Vec<TxMeters> = x.chunks_exact(BLOCK).map(|b| c.process(b, &mut out)).collect();
        let deepest = ms[50..].iter().map(|m| m.nr_db).fold(0.0, f32::min);
        let voice = ms[50..].iter().map(|m| m.nr_voice).fold(0.0, f32::max);
        assert!(deepest < -15.0 && voice > 0.5, "deepest {deepest} dB, voice {voice}");
        // A noise-only stretch (0.7–0.95 s of each second, after the delays) against the chain without it.
        let gap = |z: &[Complex32]| {
            let d = c.delay();
            let e: f32 = (1..3)
                .flat_map(|s| (s * 48_000 + 33_600 + d)..(s * 48_000 + 45_600 + d))
                .map(|i| z[i].norm_sqr())
                .sum();
            10.0 * e.max(1e-20).log10()
        };
        let (z_off, _) = run(p.clone(), &x);
        assert!(gap(&z_off) - gap(&out) > 10.0, "the gaps only {} dB down", gap(&z_off) - gap(&out));
        // Its delay counts while it's on (so an over's tail is flushed through it), and not while it's off.
        assert_eq!(TxChain::new(p.clone()).delay(), tchain(p.clone()).delay() + inputnr::LATENCY);
        // Data modes, and anything not the microphone (a test signal), go round it.
        let (_, m) = run(TxParams { input_nr: p.input_nr, ..TxParams::data(TxMode::DigU) }, &x);
        assert!(m.iter().all(|m| m.nr_db == 0.0));
        let mut c = TxChain::new(p.clone());
        c.voice_match_mic(false);
        let ms: Vec<TxMeters> = x.chunks_exact(BLOCK).map(|b| c.process(b, &mut Vec::new())).collect();
        assert!(ms.iter().all(|m| m.nr_db == 0.0) && c.delay() == tchain(p.clone()).delay());
    }

    /// Turned off and on in the middle of an over: crossfaded, no step.
    #[test]
    fn input_nr_switches_without_a_click() {
        let x = tone(400.0, 0.3, 48_000);
        let mut n = crate::input_nr::InputNr::new();
        let (on, off) = (
            crate::input_nr::InputNrParams::default(),
            crate::input_nr::InputNrParams { on: false, ..Default::default() },
        );
        let mut y = x.clone();
        for (k, b) in y.chunks_exact_mut(BLOCK).enumerate() {
            let p = if (10..30).contains(&k) { on } else { off };
            n.process(b, &p, p.on);
        }
        let step = y.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        // (a 400 Hz sine at 0.3 moves at most 0.016 a sample)
        assert!(step < 0.05, "a step of {step}");
    }

    #[test]
    fn the_noise_gate_in_the_chain() {
        // Off in every profile until asked for.
        for p in voice_profiles().into_iter().map(|v| v.1).chain([TxParams::data(TxMode::DigU)]) {
            assert!(!p.gate.on);
        }
        let x = tone(1_000.0, 10f32.powf(-60.0 / 20.0), 48_000); // a second of quiet hum, under the threshold
        let mut on = TxParams::full(TxMode::Usb);
        on.gate = crate::gate::GateParams { on: true, threshold_dbfs: -40.0, range_db: -40.0, ..Default::default() };
        let (z_off, _) = run(TxParams::full(TxMode::Usb), &x);
        let (z_on, m) = run(on.clone(), &x);
        let drop = power_at(&z_off, 1_000.0) - power_at(&z_on, 1_000.0);
        assert!(drop > 30.0, "turned down only {drop} dB");
        let last = m.last().unwrap();
        assert!(!last.gate_open && last.gate_db == -40.0 && (last.gate_dbfs - -60.0).abs() < 1.0, "{last:?}");
        // Voice over the threshold: open, the meter says so.
        let (_, m) = run(on.clone(), &tone(1_000.0, 0.3, 9_600));
        assert!(m.last().unwrap().gate_open && m.last().unwrap().gate_db == 0.0);
        // The look-ahead counts in the chain's delay (so an over's tail is flushed through it).
        assert_eq!(tchain(on.clone()).delay(), tchain(TxParams::full(TxMode::Usb)).delay() + 480);
        // Data modes go round it.
        let mut d = TxParams::data(TxMode::DigU);
        d.gate = on.gate;
        let (_, m) = run(d, &x);
        assert!(m.last().unwrap().gate_db == 0.0);
    }

    /// Full's balance, and the rag-chew's: standard speech (ANSI S3.5's long-term spectrum, dB/Hz) through the audio
    /// stages (pre-filter and EQ) comes out level within 2 dB from 160 Hz to 2.5 kHz (the rag-chew's to 2 kHz, its
    /// pre-filter closing by 3.2 kHz), Full's closing past its 3.05 kHz edge.
    /// Which profiles each mode takes, and each mode's own.
    #[test]
    fn profiles_by_mode() {
        use Profile::*;
        let takes = |m: TxMode| Profile::ALL.into_iter().filter(|p| p.supports(m)).collect::<Vec<_>>();
        assert_eq!(takes(TxMode::Usb), [Full, Essb, Ragchew, Dx, Contest]);
        assert_eq!(takes(TxMode::Lsb), takes(TxMode::Usb));
        assert_eq!(takes(TxMode::Am), [Full, Essb, Ragchew, Dx]);
        assert_eq!(takes(TxMode::Fm), [Full, Ragchew, Dx, Data]);
        assert_eq!(takes(TxMode::DigU), [Data]);
        assert_eq!(takes(TxMode::DigL), [Data]);
        for m in [TxMode::Usb, TxMode::Lsb, TxMode::DigU, TxMode::DigL, TxMode::Am, TxMode::Fm] {
            assert!(Profile::default_for(m).supports(m), "{m:?}");
            for p in Profile::ALL {
                assert!(p.for_mode(m).supports(m));
                assert_eq!(p.for_mode(m) == p, p.supports(m));
            }
        }
    }

    /// In AM and FM the voice profiles clip 3 dB at most (a plain audio clipper there) and FM's audio stops at
    /// 3 kHz; SSB keeps each as it is.
    #[test]
    fn voice_profiles_fitted_to_am_and_fm() {
        for p in [Profile::Full, Profile::Essb, Profile::Ragchew, Profile::Dx, Profile::Contest] {
            let ssb = p.params(TxMode::Usb);
            for m in [TxMode::Am, TxMode::Fm] {
                let q = p.params(m);
                assert_eq!(q.clip_db, ssb.clip_db.map(|c| c.min(AMFM_CLIP_DB)), "{p:?} {m:?}");
                let top = if m == TxMode::Fm { ssb.high_hz.min(FM_TOP_HZ) } else { ssb.high_hz };
                assert_eq!(q.high_hz, top, "{p:?} {m:?}");
                assert_eq!(
                    (q.compressor, q.eq.clone()),
                    (ssb.compressor, ssb.eq.clone()),
                    "{p:?} {m:?}: the rest as SSB's"
                );
            }
        }
        assert_eq!(TxParams::dx(TxMode::Usb).clip_db, Some(8.0));
        assert_eq!(TxParams::full(TxMode::Fm).high_hz, 3_000.0);
        assert_eq!(TxParams::essb(TxMode::Am).high_hz, 4_000.0);
    }

    #[test]
    fn full_makes_standard_speech_even() {
        const LTASS: [(f32, f32); 14] = [
            (160.0, 32.41),
            (200.0, 34.48),
            (250.0, 34.75),
            (315.0, 33.98),
            (400.0, 34.59),
            (500.0, 34.27),
            (630.0, 32.06),
            (800.0, 28.30),
            (1_000.0, 25.01),
            (1_250.0, 23.00),
            (1_600.0, 20.15),
            (2_000.0, 17.32),
            (2_500.0, 13.18),
            (3_150.0, 11.55),
        ];
        let c = tchain(TxParams::full(TxMode::Usb));
        let out: Vec<(f32, f32)> = LTASS.iter().map(|&(f, l)| (f, l + c.audio_response_db(f))).collect();
        let core = &out[..13];
        let mean = core.iter().map(|o| o.1).sum::<f32>() / core.len() as f32;
        for (f, o) in core {
            assert!((o - mean).abs() < 2.0, "at {f} Hz {:.1} dB from the mean ({out:?})", o - mean);
        }
        // (3.15 kHz is past Full's 3.05 kHz edge: the pre-filter starts taking it down)
        assert!(out[13].1 - mean < -3.5, "3.15 kHz {:.1}", out[13].1 - mean);
        let c = tchain(TxParams::ragchew(TxMode::Usb));
        let out: Vec<(f32, f32)> = LTASS.iter().map(|&(f, l)| (f, l + c.audio_response_db(f))).collect();
        let core = &out[..12];
        let mean = core.iter().map(|o| o.1).sum::<f32>() / core.len() as f32;
        for (f, o) in core {
            assert!((o - mean).abs() < 2.0, "rag-chew at {f} Hz {:.1} dB from the mean ({out:?})", o - mean);
        }
        assert!(out[12].1 - mean > -3.5, "rag-chew 2.5 kHz {:.1}", out[12].1 - mean);
    }

    /// Each profile's character: a voice-like mix (100 Hz to 3.5 kHz at equal levels) comes out with ESSB's bottom
    /// end well over Full's, Contest's gone, and the rag-chew's within the 2.9 kHz channel.
    #[test]
    fn profiles_have_their_sound() {
        let n = BLOCK * 100;
        let fs = [100.0, 300.0, 1_000.0, 2_000.0, 3_500.0];
        let x: Vec<f32> =
            (0..n).map(|i| fs.iter().map(|f| 0.06 * (2.0 * PI * f * i as f32 / RATE + f / 7.0).sin()).sum()).collect();
        let tilt = |p: TxParams| {
            let (z, _) = run(p, &x);
            (power_at(&z, 100.0) - power_at(&z, 1_000.0), power_at(&z, 3_500.0) - power_at(&z, 1_000.0))
        };
        let (full, _) = tilt(TxParams::full(TxMode::Usb));
        let (essb, essb_hi) = tilt(TxParams::essb(TxMode::Usb));
        let (contest, _) = tilt(TxParams::contest(TxMode::Usb));
        let (_, rag_hi) = tilt(TxParams::ragchew(TxMode::Usb));
        assert!(essb > full + 3.0, "ESSB's 100 Hz {essb:.1} dB vs Full's {full:.1}");
        assert!(essb_hi > -6.0, "ESSB keeps its top: {essb_hi:.1}");
        assert!(contest < -30.0, "Contest's 100 Hz {contest:.1}");
        assert!(rag_hi < -30.0, "rag-chew's 3.5 kHz {rag_hi:.1} (outside 2.9 kHz)");
    }

    /// The meters the Transmit audio window's strip shows: in ESSB, on a voice-like signal with an "s", every new
    /// stage reports what it's doing; held over blocks, the deepest cut and highest level win.
    #[test]
    fn stage_meters_report() {
        let n = BLOCK * 50;
        let voice: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / RATE;
                0.05 * (2.0 * PI * 90.0 * t).sin()
                    + 0.2 * (2.0 * PI * 700.0 * t).sin()
                    + if (t * 4.0) as u32 % 2 == 1 { 0.3 * (2.0 * PI * 6_500.0 * t).sin() } else { 0.0 }
            })
            .collect();
        let (_, ms) = run(TxParams::essb(TxMode::Usb), &voice);
        let mut held = ms[10];
        for m in &ms[11..] {
            held.merge(m);
        }
        assert!(held.eq_dbfs > -20.0 && held.eq_dbfs < 6.0, "eq {}", held.eq_dbfs);
        assert!(held.deesser_db < -3.0, "de-esser {}", held.deesser_db);
        assert!(held.bass_db > 1.0, "bass {}", held.bass_db);
        assert!(held.exciter_dbfs > -70.0, "exciter {}", held.exciter_dbfs);
        assert!(held.compressor_db < -3.0 && held.out_dbfs > -6.0, "{held:?}");
        // The levels their thresholds are against, and the average power under the peak.
        assert!(
            (held.deesser_dbfs - -12.5).abs() < 1.5,
            "the s band (−10.5 less its filter at 6.5 kHz) {}",
            held.deesser_dbfs
        );
        assert!(
            held.compressor_dbfs > -10.0 && held.compressor_dbfs < 6.0,
            "into the compressor {}",
            held.compressor_dbfs
        );
        let avg = 10.0 * held.out_pow.log10();
        assert!(avg < held.out_dbfs - 1.0 && avg > held.out_dbfs - 15.0, "average {avg} peak {}", held.out_dbfs);
        assert_eq!((held.blocks, held.modulation), (ms.len() as u32 - 10, 0.0));
        let mean = ms[10..].iter().map(|m| m.out_pow).sum::<f32>() / (ms.len() - 10) as f32;
        assert!((held.out_pow - mean).abs() < 1e-3 * mean, "held {} mean {mean}", held.out_pow);
        // Off in Full, the bass enhancer and the exciter: they read nothing (its light de-esser reads its band).
        let (_, ms) = run(TxParams::full(TxMode::Usb), &voice);
        let m = ms.last().unwrap();
        assert!(m.bass_db == 0.0 && m.exciter_dbfs <= -120.0, "{m:?}");
        assert!(m.deesser_dbfs > -120.0, "{m:?}");
    }

    /// The leveller's gain is shown as it is: up on a quiet voice (no further than its most), down on a loud one.
    /// The expander's level is the voice's, whichever side of the threshold it's on.
    #[test]
    fn the_leveller_reads_up_and_down_and_the_expander_its_level() {
        let tone =
            |a: f32| -> Vec<f32> { (0..BLOCK * 50).map(|i| a * (2.0 * PI * 700.0 * i as f32 / RATE).sin()).collect() };
        let mut p = TxParams::full(TxMode::Usb);
        p.eq_on = false;
        p.leveller = Leveller { on: true, target_dbfs: -6.0, max_gain_db: 15.0, decay_ms: 500.0, freeze_dbfs: -50.0 };
        p.expander.on = true;
        p.expander.threshold_dbfs = -50.0;
        let last = |a: f32| *run(p.clone(), &tone(a)).1.last().unwrap();
        let (quiet, loud) = (last(0.01), last(0.9));
        assert!((quiet.leveller_db - 15.0).abs() < 0.5, "quiet {}", quiet.leveller_db);
        assert!(loud.leveller_db < -3.0 && loud.leveller_db > -7.0, "loud {}", loud.leveller_db);
        assert!(
            (quiet.expander_dbfs - -40.0).abs() < 1.5 && (loud.expander_dbfs - -0.9).abs() < 1.5,
            "{} {}",
            quiet.expander_dbfs,
            loud.expander_dbfs
        );
        p.leveller.on = false;
        assert_eq!(run(p, &tone(0.9)).1.last().unwrap().leveller_db, 0.0);
    }

    /// AM's and FM's modulation: the audio's peak into the modulator, held at 1 by its clipper.
    #[test]
    fn modulation_reads_the_audio_into_the_modulator() {
        for p in [TxParams::full(TxMode::Am), TxParams::full(TxMode::Fm)] {
            let at = |a: f32| {
                let mut p = p.clone();
                (p.leveller.on, p.compressor.on, p.eq_on, p.expander.on, p.clip_db, p.fm_preemphasis) =
                    (false, false, false, false, None, false);
                let x: Vec<f32> = (0..BLOCK * 50).map(|i| a * (2.0 * PI * 1_000.0 * i as f32 / RATE).sin()).collect();
                run(p, &x).1.last().unwrap().modulation
            };
            // (−6 dBFS is full modulation)
            assert!((at(0.25) - 0.5).abs() < 0.05, "half: {}", at(0.25));
            assert!((at(0.8) - 1.0).abs() < 0.01, "over: {}", at(0.8));
        }
    }

    /// Post gain drives the ALC: the average power rises, the peaks stay under the ceiling (no sample past it),
    /// the ALC meter shows the reduction, and the emission stays in its passband. Not in AM.
    #[test]
    fn post_gain_drives_the_alc() {
        let n = BLOCK * 100;
        let x: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / RATE;
                (0.3 * (2.0 * PI * 3.0 * t).sin().abs() + 0.05)
                    * ((2.0 * PI * 400.0 * t).sin() + 0.5 * (2.0 * PI * 1_300.0 * t).sin())
            })
            .collect();
        let avg = |z: &[Complex32]| {
            db((z[z.len() / 2..].iter().map(|v| v.norm_sqr()).sum::<f32>() / (z.len() / 2) as f32).sqrt())
        };
        let mut p = TxParams::essb(TxMode::Usb);
        p.post_gain_db = 0.0;
        let (z0, m0) = run(p.clone(), &x);
        p.post_gain_db = 8.0;
        let (z8, m8) = run(p.clone(), &x);
        // (The ALC follows the syllables, not the waveform's peaks inside them: the average rises a little, the
        // peaks already at the ceiling (the peak leveller's); the clipper is what lowers the waveform's crest.)
        assert!(avg(&z8) > avg(&z0), "average {:.1} → {:.1} dBFS", avg(&z0), avg(&z8));
        assert!(m8.iter().all(|m| m.clamps == 0 && m.out_dbfs <= db(ALC_CEILING) + 1e-3));
        let alc0 = m0.iter().map(|m| m.alc_db).fold(0.0, f32::min);
        let alc8 = m8.iter().map(|m| m.alc_db).fold(0.0, f32::min);
        assert!(alc8 < alc0 - 4.0, "ALC {alc0:.1} → {alc8:.1} dB");
        let (lo, hi) = p.clamped();
        assert!(
            power_at(&z8, hi + 600.0) < power_at(&z8, 1_300.0) - 40.0
                && power_at(&z8, -lo - 600.0) < power_at(&z8, 1_300.0) - 40.0
        );
        // AM: untouched (the carrier mustn't be squashed).
        let mut a = p.clone();
        a.mode = TxMode::Am;
        let (za, _) = run(a.clone(), &x);
        a.post_gain_db = 0.0;
        let (zb, _) = run(a, &x);
        assert_eq!(za, zb);
    }

    /// A voice-like signal: syllables (a few harmonics of a wandering pitch, through a 3 Hz envelope) with gaps
    /// between words, peaking at `peak_dbfs`.
    fn speechlike(secs: f32, peak_dbfs: f32) -> Vec<f32> {
        let n = (secs * RATE) as usize / BLOCK * BLOCK;
        let mut ph = 0f32;
        let mut x: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / RATE;
                let f0 = 120.0 + 30.0 * (2.0 * PI * 0.7 * t).sin();
                ph += 2.0 * PI * f0 / RATE;
                let syl = (2.0 * PI * 3.0 * t).sin().max(0.0).powf(1.5);
                let word = if (t * 0.8).fract() < 0.75 { 1.0 } else { 0.0 };
                let h = (1..12).map(|k| (k as f32 * ph).sin() / (k as f32).powf(0.8)).sum::<f32>();
                syl * word * h
            })
            .collect();
        let pk = x.iter().fold(0f32, |m, v| m.max(v.abs()));
        let g = undb(peak_dbfs) / pk;
        x.iter_mut().for_each(|v| *v *= g);
        x
    }

    /// Every voice profile makes the most of the radio: whatever the mic's level (a loud one, an ordinary one, a
    /// quiet one), once settled the syllables' peaks reach the ALC's ceiling (full peak power) and no sample passes
    /// it. Over after over: the peak leveller's gain carries over.
    #[test]
    fn every_voice_profile_reaches_full_peak_power() {
        for (name, p) in voice_profiles().into_iter().chain([("lsb", TxParams::ragchew(TxMode::Lsb))]) {
            for mic in [-6.0, -18.0, -30.0] {
                let x = speechlike(8.0, mic);
                let (z, _) = run(p.clone(), &x);
                let peak = z.iter().map(|v| v.norm()).fold(0f32, f32::max);
                assert!(peak <= ALC_CEILING + 1e-4, "{name} at {mic} dBFS: a sample at {peak}");
                // (the last 4 s: the words' loudest blocks)
                let mut blocks: Vec<f32> =
                    z[z.len() / 2..].chunks(BLOCK).map(|b| b.iter().map(|v| v.norm()).fold(0f32, f32::max)).collect();
                blocks.sort_by(|a, b| a.partial_cmp(b).unwrap());
                let top = db(*blocks.last().unwrap());
                let p90 = db(blocks[blocks.len() * 9 / 10]);
                assert!(
                    top > db(ALC_CEILING) - 0.3 && p90 > db(ALC_CEILING) - 1.5,
                    "{name} at {mic} dBFS: its peaks reach only {top:.2} dBFS ({p90:.2} for 90 %)"
                );
            }
        }
        // The next over starts where the last left off (a quiet mic: the gain already up).
        let mut c = tchain(TxParams::full(TxMode::Usb));
        let mut out = Vec::new();
        for b in speechlike(6.0, -30.0).chunks_exact(BLOCK) {
            c.process(b, &mut out);
        }
        let g = c.pl_gain;
        c.start();
        // (the leveller ahead of it has 18 dB: what's left for this one at −30 dBFS is a dB or two)
        assert!(db(g) > 1.0 && c.pl_gain == g, "gain {:.1} dB", db(g));
    }

    /// The pre-filter's slopes: a Butterworth of each order, -3 dB at its corner and 6 dB an octave per order beyond.
    #[test]
    fn prefilter_slopes_are_butterworth() {
        // The digital Butterworth (bilinear, the corner prewarped): exactly the analogue one at tan(πf/fs).
        let warp = |f: f32| (PI * f / RATE).tan();
        let ideal = |f: f32, fc: f32, order: u32, high: bool| {
            let x = if high { warp(fc) / warp(f) } else { warp(f) / warp(fc) };
            -10.0 * (1.0 + x.powi(2 * order as i32)).log10()
        };
        for order in 1..=8u32 {
            let hp = butterworth(200.0, order, true);
            let lp = butterworth(2_000.0, order, false);
            assert_eq!(hp.len(), order.div_ceil(2) as usize);
            let r = |v: &[Biquad], f: f32| v.iter().map(|b| b.response_db(f)).sum::<f32>();
            for f in [50.0, 100.0, 141.0, 200.0, 400.0, 2_000.0, 4_000.0, 8_000.0] {
                assert!(
                    (r(&hp, f) - ideal(f, 200.0, order, true)).abs() < 0.05,
                    "order {order} HP at {f}: {:.2} vs {:.2}",
                    r(&hp, f),
                    ideal(f, 200.0, order, true)
                );
                assert!(
                    (r(&lp, f) - ideal(f, 2_000.0, order, false)).abs() < 0.05,
                    "order {order} LP at {f}: {:.2} vs {:.2}",
                    r(&lp, f),
                    ideal(f, 2_000.0, order, false)
                );
            }
            // -3 dB at the corner, about 6 dB an octave per order beyond.
            assert!((r(&hp, 200.0) + 3.01).abs() < 0.05);
            assert!((r(&hp, 100.0) + 6.02 * order as f32).abs() < 1.0);
        }
    }

    /// The passband graph's curve is what the chain does: tones through it (every other process off) against the
    /// curve, for SSB (both sidebands) and AM, odd and even slopes.
    #[test]
    fn the_passband_curve_is_what_goes_out() {
        let shapes = [
            (TxMode::Usb, 300.0, 2_700.0, 200.0, 3, 3_000.0, 6),
            (TxMode::Lsb, 100.0, 3_000.0, 150.0, 1, 2_500.0, 8),
            (TxMode::Am, 0.0, 4_000.0, 120.0, 2, 3_500.0, 5),
        ];
        for (mode, lo, hi, hp, hpo, lp, lpo) in shapes {
            let mut p = TxParams::full(mode);
            (p.low_hz, p.high_hz, p.prefilter_hp_hz, p.prefilter_hp_order, p.prefilter_lp_hz, p.prefilter_lp_order) =
                (lo, hi, hp, hpo, lp, lpo);
            p.expander.on = false;
            p.deesser.on = false;
            p.enhancer.bass_on = false;
            p.enhancer.exciter_on = false;
            p.leveller.on = false;
            p.compressor.on = false;
            p.clip_db = None;
            p.cessb = false;
            p.eq_on = false;
            p.peak_leveller = false;
            p.cfc.on = false;
            p.gate.on = false;
            p.fm_ctcss_hz = 0.0;
            let freqs = [90.0, 160.0, 250.0, 400.0, 1_000.0, 2_200.0, 2_650.0, 2_900.0, 3_300.0];
            let curve = passband_response_db(&p, &freqs);
            let measure = |f: f32| {
                let (z, _) = run(p.clone(), &tone(f, 0.05, BLOCK * 30));
                // (AM: the carrier apart, the tone is a sideband pair: one side's power)
                power_at(&z, if p.mode.lower() { -f } else { f }) - db(0.05)
            };
            let offset = measure(1_000.0) - curve[4];
            for (f, want) in freqs.iter().zip(&curve) {
                if *want < -45.0 {
                    continue;
                }
                let got = measure(*f) - offset;
                assert!((got - want).abs() < 0.6, "{mode:?} at {f} Hz: the chain {got:.1} dB, the curve {want:.1} dB");
            }
            assert!(curve[4].abs() < 0.2, "{mode:?}: flat mid-band ({:.2})", curve[4]);
        }
    }

    /// AM's crest and FM's constant envelope go out at full scale too (under the ceilings).
    #[test]
    fn am_and_fm_use_full_scale() {
        let x = speechlike(4.0, -6.0);
        for (mode, lo) in [(TxMode::Am, -0.6), (TxMode::Fm, -0.6)] {
            let (z, _) = run(TxParams::full(mode), &x);
            let peak = db(z[z.len() / 2..].iter().map(|v| v.norm()).fold(0f32, f32::max));
            assert!(peak > lo && peak <= db(CE_CEILING.max(ALC_CEILING)) + 1e-3, "{mode:?}: {peak:.2} dBFS");
        }
    }

    fn voice_profiles() -> Vec<(&'static str, TxParams)> {
        vec![
            ("full", TxParams::full(TxMode::Usb)),
            ("dx", TxParams::dx(TxMode::Usb)),
            ("essb", TxParams::essb(TxMode::Usb)),
            ("ragchew", TxParams::ragchew(TxMode::Usb)),
            ("contest", TxParams::contest(TxMode::Usb)),
        ]
    }

    /// Power at frequency f (Hz) of the complex output (a single-bin DFT over the second half).
    fn power_at(z: &[Complex32], f: f32) -> f32 {
        let s = &z[z.len() / 2..];
        let mut acc = Complex32::default();
        for (i, v) in s.iter().enumerate() {
            acc += v * Complex32::from_polar(1.0, -2.0 * PI * f * i as f32 / RATE);
        }
        db(acc.norm() / s.len() as f32)
    }

    /// FM: the output's instantaneous frequency (Hz), the deviation as audio.
    fn fm_audio(z: &[Complex32]) -> Vec<f32> {
        z.windows(2).map(|w| (w[1] * w[0].conj()).arg() * RATE / (2.0 * PI)).collect()
    }

    /// The amplitude of a frequency in real audio (over its second half).
    fn amp_at(a: &[f32], f: f32) -> f32 {
        let s = &a[a.len() / 2..];
        let mut acc = Complex32::default();
        for (i, &v) in s.iter().enumerate() {
            acc += v * Complex32::from_polar(1.0, -2.0 * PI * f * i as f32 / RATE);
        }
        2.0 * acc.norm() / s.len() as f32
    }

    fn fm_plain() -> TxParams {
        let mut p = TxParams::full(TxMode::Fm);
        p.expander.on = false;
        p.leveller.on = false;
        p.compressor.on = false;
        p.eq_on = false;
        p.rotator_sections = 0;
        p.prefilter_hp_hz = 0.0;
        p.clip_db = Some(0.0);
        p
    }

    #[test]
    fn the_cfc_raises_quiet_speech_bands_and_adds_its_delay() {
        let mut p = TxParams::full(TxMode::Usb);
        p.expander.on = false;
        p.leveller.on = false;
        p.compressor.on = false;
        p.clip_db = None;
        p.cessb = false;
        p.eq_on = false;
        let off = tchain(p.clone());
        p.cfc = crate::cfc::CfcSpec { on: true, precomp_db: 6.0, ..Default::default() };
        let on = tchain(p.clone());
        assert_eq!(on.delay() - off.delay(), crate::cfc::N - 1);
        let x = tone(1_000.0, 0.01, BLOCK * 40);
        let (z0, _) = run(TxParams { cfc: Default::default(), ..p.clone() }, &x);
        let (z1, m) = run(p, &x);
        let gain = power_at(&z1, 1_000.0) - power_at(&z0, 1_000.0);
        assert!((gain - 6.0).abs() < 0.3, "{gain}");
        assert!((m.last().unwrap().cfc_db - 6.0).abs() < 0.5, "meter {}", m.last().unwrap().cfc_db);
    }

    #[test]
    fn fm_pre_emphasis_lifts_the_top_6_db_an_octave() {
        let dev = |f: f32, pre: bool| {
            let mut p = fm_plain();
            p.fm_preemphasis = pre;
            let (z, _) = run(p, &tone(f, 0.02, BLOCK * 40));
            amp_at(&fm_audio(&z), f)
        };
        // Flat without; with it, 0 dB at 1 kHz and about +6 dB an octave above (+9.6 dB at 3 kHz, the pole there).
        let flat = dev(1_000.0, false);
        assert!((dev(2_000.0, false) / flat - 1.0).abs() < 0.05);
        let r = |f| 20.0 * (dev(f, true) / flat).log10();
        assert!(r(1_000.0).abs() < 0.3, "1 kHz: {}", r(1_000.0));
        assert!((r(2_000.0) - 5.4).abs() < 1.0, "2 kHz: {}", r(2_000.0));
        assert!(r(500.0) < -3.0, "500 Hz: {}", r(500.0));
    }

    /// FM's emission filter passes its sidebands (± the deviation plus the audio's top), so a clipped tone's
    /// deviation stays at its setting whatever the top (cut to ± the top, it came out up to 8% over), and nothing
    /// goes out past Carson's width.
    #[test]
    fn fm_deviation_holds_at_any_audio_top_and_stays_in_carsons_width() {
        for (top, dev) in
            [(2_900.0, 2_500.0), (3_050.0, 2_500.0), (3_200.0, 2_500.0), (4_000.0, 2_500.0), (3_000.0, 5_000.0)]
        {
            let mut p = fm_plain();
            p.fm_preemphasis = false;
            (p.high_hz, p.fm_deviation_hz) = (top, dev);
            let (z, _) = run(p, &tone(1_000.0, 0.5, BLOCK * 40));
            let a = fm_audio(&z);
            let peak = a[a.len() / 2..].iter().fold(0f32, |m, v| m.max(v.abs()));
            assert!((peak / dev - 1.0).abs() < 0.03, "top {top}, deviation {dev}: peak {peak}");
            let carrier = power_at(&z, 0.0).max(power_at(&z, 1_000.0));
            for f in [top + dev + 1_500.0, -(top + dev + 1_500.0)] {
                assert!(power_at(&z, f) - carrier < -60.0, "top {top}: {f} Hz {:.1} dB", power_at(&z, f) - carrier);
            }
        }
    }

    #[test]
    fn fm_ctcss_goes_under_the_audio_at_15_percent_and_the_peak_holds() {
        let mut p = fm_plain();
        p.fm_preemphasis = false;
        p.fm_ctcss_hz = 88.5;
        let dev = p.fm_deviation_hz;
        // Loud audio (clipped): the peak deviation stays within the setting.
        let (z, _) = run(p.clone(), &tone(1_000.0, 0.5, BLOCK * 40));
        let a = fm_audio(&z);
        let tone_dev = amp_at(&a, 88.5);
        assert!((tone_dev / dev - 0.15).abs() < 0.01, "the tone at {tone_dev} Hz");
        let peak = a[a.len() / 2..].iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!(peak < dev * 1.03, "peak deviation {peak}");
        // Voice under 300 Hz is kept off the tone: a 150 Hz tone in the mic is 20 dB or more down.
        let (z, _) = run(p.clone(), &tone(150.0, 0.02, BLOCK * 40));
        let mut q = p.clone();
        q.fm_ctcss_hz = 0.0;
        let (z0, _) = run(q, &tone(150.0, 0.02, BLOCK * 40));
        let cut = 20.0 * (amp_at(&fm_audio(&z), 150.0) / amp_at(&fm_audio(&z0), 150.0)).log10();
        assert!(cut < -20.0, "150 Hz only {cut} dB down");
    }

    /// With the dynamics off, the chain's response across the passband is its EQ and pre-filter curve (the
    /// band-passes and the phase rotator flat), for each voice profile.
    #[test]
    fn audio_response_follows_eq() {
        let mut voice = TxParams::full(TxMode::Usb);
        voice.voice_eq = vec![-6.0, -3.0, -4.0, -2.0, 0.0, 1.0, 4.0, 8.0, 10.0, 0.0];
        for (name, mut p) in voice_profiles().into_iter().chain([("full, the voice corrected", voice)]) {
            p.expander.on = false;
            p.deesser.on = false;
            p.enhancer.bass_on = false;
            p.enhancer.exciter_on = false;
            p.leveller.on = false;
            p.compressor.on = false;
            p.clip_db = None;
            p.cessb = false;
            p.peak_leveller = false;
            let c = tchain(p.clone());
            let (lo, hi) = p.clamped();
            let mut errs = Vec::new();
            let mut f = lo + 150.0;
            while f < hi - 150.0 {
                // (quiet enough that the ALC never acts, even where the EQ lifts 18 dB)
                let x = tone(f, 0.01, BLOCK * 30);
                let (z, _) = run(p.clone(), &x);
                // Out: the tone (analytic, gain 2 at bp0, so the same amplitude), after the drive and headroom.
                let got = power_at(&z, f) - db(0.01);
                errs.push((f, got - c.audio_response_db(f)));
                f *= 1.15;
            }
            let mean = errs.iter().map(|e| e.1).sum::<f32>() / errs.len() as f32;
            for (f, e) in &errs {
                assert!(
                    (e - mean).abs() < 1.0,
                    "{name}: at {f:.0} Hz the response is {:.1} dB off its EQ curve ({errs:?})",
                    e - mean
                );
            }
        }
    }

    /// A loud onset after a quiet passage meets the compressor's gain already down (its look-ahead): the clipper
    /// sees no more than its set depth (plus a dB), in every voice profile.
    #[test]
    fn onset_does_not_overshoot_into_the_clipper() {
        for (name, p) in voice_profiles() {
            let depth = p.clip_db.unwrap_or(0.0);
            let _ = depth;
            let mut x = tone(1_000.0, 0.01, BLOCK * 50); // −40 dBFS, 1 s: the compressor's make-up fully up
            for k in 0..6 {
                // Syllable-like bursts at −6 dBFS with gaps (near one frequency: the EQ's slope, up to 14 dB across
                // the band, would otherwise be what differs between the bursts and the steady tone, not the onset).
                x.extend(tone(1_000.0 + 20.0 * k as f32, 0.5, BLOCK * 5));
                x.extend(tone(1_000.0, 0.01, BLOCK * 10));
            }
            let (_, ms) = run(p.clone(), &x);
            let worst = ms.iter().map(|m| m.clip_db).fold(0.0, f32::max);
            // The same bursts held steady: what the profile's calibration gives without any onset.
            let (_, st) = run(p, &tone(1_100.0, 0.5, BLOCK * 100));
            let steady = st[50..].iter().map(|m| m.clip_db).fold(0.0, f32::max);
            assert!(steady <= depth + 1.5, "{name}: steady {steady:.1} dB, depth {depth:.1}");
            assert!(worst <= steady + 1.0, "{name}: the clipper saw {worst:.1} dB at an onset, {steady:.1} steady");
        }
    }

    /// USB: a 1 kHz tone comes out at +1 kHz; the image at −1 kHz is far down. LSB the other way.
    #[test]
    fn sideband_and_image() {
        let x = tone(1_000.0, 0.3, BLOCK * 50);
        for (mode, want, image) in [(TxMode::DigU, 1_000.0, -1_000.0), (TxMode::DigL, -1_000.0, 1_000.0)] {
            let (z, _) = run(TxParams::data(mode), &x);
            let (s, i) = (power_at(&z, want), power_at(&z, image));
            assert!(s - i > 65.0, "{mode:?}: {s:.1} vs image {i:.1}");
        }
    }

    /// Outside the passband the emission is far down (the final filter defines it), even with heavy clipping.
    #[test]
    fn out_of_band() {
        // Two tones, hard into the DX profile: clipper 8 dB + CESSB.
        let n = BLOCK * 60;
        let x: Vec<f32> = tone(700.0, 0.4, n).iter().zip(tone(1_900.0, 0.4, n)).map(|(a, b)| a + b).collect();
        let (z, _) = run(TxParams::dx(TxMode::Usb), &x);
        let inband = power_at(&z, 700.0).max(power_at(&z, 1_900.0));
        for f in [3_500.0f32, 4_500.0, 6_000.0, -500.0, -2_000.0] {
            let p = power_at(&z, f);
            assert!(inband - p > 55.0, "{f} Hz: {:.1} dB below", inband - p);
        }
    }

    /// No sample ever passes the ALC's ceiling, whatever goes in.
    #[test]
    fn alc_ceiling() {
        let x: Vec<f32> = (0..BLOCK * 40)
            .map(|i| if (i / 4_000) % 2 == 0 { 0.9 } else { 0.05 } * ((i as f32) * 0.13).sin())
            .collect();
        for p in [TxParams::data(TxMode::DigU), TxParams::full(TxMode::Usb), TxParams::dx(TxMode::Lsb)] {
            let mut p = p;
            p.mic_gain_db = 20.0;
            let (z, ms) = run(p, &x);
            let peak = z.iter().map(|v| v.norm()).fold(0f32, f32::max);
            assert!(peak <= ALC_CEILING + 1e-4, "peak {peak}");
            assert!(ms.iter().all(|m| m.clamps == 0));
        }
    }

    /// The compressor's auto make-up keeps a −6 dBFS peak tone at about −6 dBFS whatever the ratio.
    #[test]
    fn compressor_makeup() {
        let mut p = TxParams::data(TxMode::Usb);
        p.compressor = TxParams::dx(TxMode::Usb).compressor;
        let x = tone(1_000.0, undb(-6.0), BLOCK * 50);
        let mut c = tchain(p);
        let mut out = Vec::new();
        for b in x.chunks_exact(BLOCK) {
            c.audio.copy_from_slice(b);
            let mut m = TxMeters::default();
            c.dynamics(&mut m);
            out.extend_from_slice(&c.audio);
        }
        let pk = out[out.len() / 2..].iter().fold(0f32, |a, v| a.max(v.abs()));
        assert!((db(pk) + 6.0).abs() < 1.0, "peak {:.2} dBFS", db(pk));
    }

    /// The leveller brings quiet speech-level audio up toward its target (within its maximum gain).
    #[test]
    fn leveller() {
        let mut p = TxParams::data(TxMode::Usb);
        p.leveller = TxParams::dx(TxMode::Usb).leveller;
        let x = tone(800.0, undb(-15.0), BLOCK * 100);
        let mut c = tchain(p);
        let mut out = Vec::new();
        for b in x.chunks_exact(BLOCK) {
            c.audio.copy_from_slice(b);
            let mut m = TxMeters::default();
            c.dynamics(&mut m);
            out.extend_from_slice(&c.audio);
        }
        let pk = out[out.len() / 2..].iter().fold(0f32, |a, v| a.max(v.abs()));
        assert!((db(pk) + 6.0).abs() < 1.0, "peak {:.2} dBFS", db(pk));
    }

    /// A constant envelope (a data encoder's): a tone, and RTTY's FSK (45.45 Bd, 170 Hz, phase continuous), at
    /// −6 dBFS go out 0.5 dB under full scale: the ALC never acts (not at the start, not at a shift), nothing clamped.
    #[test]
    fn constant_envelope_data_level() {
        let n = BLOCK * 100;
        let mut fsk = vec![0f32; n];
        let (mut ph, mut bit) = (0f64, 0usize);
        for (i, v) in fsk.iter_mut().enumerate() {
            if i % 1_056 == 0 {
                bit = bit.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            }
            ph += if (bit >> 16) & 1 == 1 { 1_585.0 } else { 1_415.0 } / 48_000.0;
            *v = undb(-6.0) * (ph * std::f64::consts::TAU).sin() as f32;
        }
        for mut x in [tone(1_500.0, undb(-6.0), n), fsk] {
            // (faded in over 5 ms, as the encoders' waveforms start: a full-scale step would ring in the band-pass)
            for (i, v) in x.iter_mut().take(240).enumerate() {
                *v *= (0.5 - 0.5 * (std::f32::consts::PI * i as f32 / 240.0).cos()) as f32;
            }
            let mut p = TxParams::data(TxMode::DigU);
            p.constant_envelope = true;
            let (z, ms) = run(p, &x);
            let alc = ms.iter().map(|m| m.alc_db).fold(0f32, f32::min);
            assert!(alc > -0.01, "ALC {alc:.2}");
            assert_eq!(ms.iter().map(|m| m.clamps).sum::<u32>(), 0);
            let pk = z[z.len() / 2..].iter().map(|v| v.norm()).fold(0f32, f32::max);
            assert!(db(pk) > -0.7 && db(pk) < -0.2, "{:.2}", db(pk));
        }
    }

    /// PSK (a moving envelope), at the level its encoder's waveform is sent: the ALC never acts, nothing's clamped, and
    /// what goes out is what came in, its dips to nothing and its peaks (a linear chain: third order more than 50 dB
    /// down while it idles).
    #[test]
    fn a_psk_signal_goes_out_linearly() {
        let n = 48_000 * 8;
        for (hz, idle) in [(1_000.0f64, true), (1_500.0, false)] {
            let mut tx = psk::Tx::new(psk::Settings { mode: psk::Mode::Psk31, reverse: false }, hz, 48_000);
            if !idle {
                tx.push("CQ CQ CQ de M0ABC M0ABC the quick brown fox");
            }
            let mut x = vec![0f32; n];
            assert_eq!(tx.fill(&mut x), n);
            for v in &mut x {
                *v *= undb(-6.0);
            }
            let (z, ms) = run(TxParams::data(TxMode::DigU), &x);
            let alc = ms.iter().map(|m| m.alc_db).fold(0f32, f32::min);
            assert!(alc > -0.05, "ALC {alc:.2}");
            assert_eq!(ms.iter().map(|m| m.clamps).sum::<u32>(), 0);
            let pk = z[z.len() / 2..].iter().map(|v| v.norm()).fold(0f32, f32::max);
            assert!(db(pk) > -2.0 && db(pk) < -1.0, "{:.2}", db(pk));
            // (and what goes out reads, as it was sent)
            let set = psk::rx::RxSettings {
                mode: psk::Mode::Psk31,
                hz,
                sense: psk::rx::Sense::Auto,
                afc: true,
                squelch: psk::rx::Squelch::Normal,
            };
            let mut rx = psk::rx::Rx::new(set, 48_000);
            rx.process(&z.iter().map(|v| v.re).collect::<Vec<_>>());
            let text: String = rx
                .take_events()
                .into_iter()
                .filter_map(|e| if let psk::rx::Event::Char(c, _) = e { Some(c) } else { None })
                .collect();
            assert!(if idle { text.is_empty() } else { text.starts_with("CQ CQ CQ de M0ABC") }, "{text:?}");
            if idle {
                // (whole periods of the reversals)
                let mid = &z[z.len() - 30 * 3_072..];
                let (a, b) = (power_at(mid, hz as f32 + 15.625), power_at(mid, hz as f32 + 46.875));
                assert!(a - b > 50.0, "{a:.1} against {b:.1}");
            }
        }
    }

    /// Data: a single tone at −6 dBFS comes out clean (no ALC action) near the ceiling.
    #[test]
    fn data_level() {
        let (z, ms) = run(TxParams::data(TxMode::DigU), &tone(1_500.0, undb(-6.0), BLOCK * 50));
        let m = ms.last().unwrap();
        assert!(m.alc_db > -0.1, "ALC {:.2}", m.alc_db);
        let pk = z[z.len() / 2..].iter().map(|v| v.norm()).fold(0f32, f32::max);
        assert!(db(pk) > -2.0 && db(pk) < -1.0, "{:.2}", db(pk));
    }

    /// The microphone's correction: its ten faders ahead of the profile's EQ (in the curve shown too), kept through a
    /// profile's settings; none in data modes, nor with anything but ten values.
    #[test]
    fn the_voice_correction_is_in_the_curve() {
        let base = TxParams::full(TxMode::Usb);
        let with = |p: &TxParams, v: Vec<f32>| TxParams { voice_eq: v, ..p.clone() };
        let gains = vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 6.0, 0.0, 0.0];
        let diff = |p: TxParams, f: f32| {
            tchain(p.clone()).audio_response_db(f) - tchain(TxParams { voice_eq: vec![], ..p }).audio_response_db(f)
        };
        assert!((diff(with(&base, gains.clone()), 2_500.0) - 6.0).abs() < 0.2);
        assert!(diff(with(&base, gains.clone()), 1_000.0).abs() < 0.5);
        assert!((diff(with(&TxParams::essb(TxMode::Lsb), gains.clone()), 2_500.0) - 6.0).abs() < 0.2);
        assert_eq!(diff(with(&TxParams::data(TxMode::DigU), gains.clone()), 2_500.0), 0.0);
        assert_eq!(diff(with(&base, vec![6.0; 9]), 2_500.0), 0.0);
        // None in any profile until set.
        for (_, p) in voice_profiles() {
            assert!(p.voice_eq.is_empty());
        }
        // Set and cleared on a running chain.
        let mut c = tchain(base.clone());
        c.configure(with(&base, gains.clone()));
        assert!((c.audio_response_db(2_500.0) - tchain(base.clone()).audio_response_db(2_500.0) - 6.0).abs() < 0.2);
        c.configure(base.clone());
        assert_eq!(c.audio_response_db(2_500.0), tchain(base).audio_response_db(2_500.0));
    }

    /// "Match my voice" in the chain: only when started, it hears the microphone (voice modes, not data) until it has
    /// its speech, keeps on through the start of an over, and leaves its result and a count of results.
    #[test]
    fn matching_the_voice_in_the_chain() {
        let mut seed = 7u64;
        let mut noise = |n: usize| -> Vec<f32> {
            (0..n)
                .map(|_| {
                    seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                    ((seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.2
                })
                .collect()
        };
        let feed = |c: &mut TxChain, x: &[f32]| {
            let mut out = Vec::new();
            for b in x.chunks_exact(BLOCK) {
                out.clear();
                c.process(b, &mut out);
            }
        };
        let mut c = tchain(TxParams::full(TxMode::Usb));
        // Nothing until asked.
        feed(&mut c, &noise(BLOCK * 100));
        assert_eq!(c.voice_match(), VoiceMatchState { need_s: crate::voicematch::NEED_S, ..Default::default() });
        c.voice_match_start();
        feed(&mut c, &noise(BLOCK * 250));
        let s = c.voice_match();
        assert!(s.running && (s.speech_s - 5.0).abs() < 0.1 && s.gains.is_none() && s.done == 0, "{s:?}");
        // An over's start keeps it; a data mode doesn't feed it, nor a test signal.
        c.start();
        c.configure(TxParams::data(TxMode::DigU));
        feed(&mut c, &noise(BLOCK * 250));
        assert!((c.voice_match().speech_s - s.speech_s).abs() < 0.1, "{:?}", c.voice_match());
        c.configure(TxParams::full(TxMode::Usb));
        c.voice_match_mic(false);
        c.start();
        feed(&mut c, &noise(BLOCK * 250));
        assert!((c.voice_match().speech_s - s.speech_s).abs() < 0.1, "{:?}", c.voice_match());
        c.voice_match_mic(true);
        feed(&mut c, &noise(BLOCK * 900));
        let s = c.voice_match();
        assert!(!s.running && s.done == 1 && s.speech_s == 0.0, "{s:?}");
        let g = s.gains.expect("a result");
        // White noise is far brighter than speech: the top comes down; the bottom bands never go up.
        assert!(g[0] <= 0.0 && g[1] <= 0.0 && g[9] == 0.0 && g[8] < g[3], "{g:?}");
        // The result stays through an over's start; started again, it's dropped until the next; cancelled, it stops.
        c.start();
        assert_eq!(c.voice_match().gains, Some(g));
        c.voice_match_start();
        assert!(c.voice_match().running && c.voice_match().gains.is_none() && c.voice_match().done == 1);
        feed(&mut c, &noise(BLOCK * 50));
        c.voice_match_cancel();
        feed(&mut c, &noise(BLOCK * 50));
        let s = c.voice_match();
        assert!(!s.running && s.speech_s == 0.0 && s.done == 1, "{s:?}");
    }
}
