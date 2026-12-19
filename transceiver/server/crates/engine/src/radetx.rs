//! RADE on the air: FreeDV's RADE digital voice, V1 or V2, made from the microphone, in the transmitter's voice path
//! (keyed by PTT, VOX, the foot switch, CAT, with the lease and time-out, any microphone).
//!
//! The microphone (48 kHz) goes through RADE's front: the DC block, the mic gain, Input NR and the EQ (with the
//! voice match's correction) as the settings have them, FreeDV's own front (its noise suppression and mic EQ): the
//! encoder codes the voice's spectral shape, so the EQ is heard at the far end, where the voice chain's dynamics
//! would only be undone (it doesn't code the level, and the modem's own is set after it); then to 16 kHz, into the
//! encoder (the `rade` crate: the pinned C), which makes a modem frame from each frame's worth of speech: V1 120 ms
//! (960 complex samples at 8 kHz, 30 carriers between about 750 and 2250 Hz), V2 40 ms (320, 14 carriers between
//! about 1060 and 1880 Hz). The modem signal comes back to 48 kHz, an analytic signal whose real part is the audio
//! the chain sends: flat, the data settings (`tx.rs`), as any data signal; its envelope varies (OFDM: V1 a little,
//! clipped; V2 more, 3.3 dB PAPR), so it goes out as voice does, peaks at −1.5 dBFS (`Envelope::Varying`).
//!
//! The modem must never pause (a gap costs the far end its sync), so the transmitter pulls it at the radio's pace
//! and fills a microphone frame that hasn't come in time with silence (`tx.rs`). At the end of an over the speech
//! in hand is completed with silence and the end-of-over frame follows: V1's carries the station's callsign, V2
//! sends it all through the over, a bit in every frame.

use dsp::input_nr::{InputNr, InputNrMeter};
use dsp::tx::{BLOCK, Biquad, EqBand, TxParams};
use num_complex::Complex32;

/// The chain's passband for the modem signal, Hz above the carrier (V1's carriers span about 750–2250 Hz, V2's
/// about 1060–1880 Hz inside its own 300–2700 Hz filter).
pub const LO_HZ: f32 = 600.0;
pub const HI_HZ: f32 = 2_400.0;
/// How far under the voice chain's target RADE's leveller brings the speech, dB.
pub const LEV_HEADROOM_DB: f32 = 3.0;
/// The modem audio into the chain: the real part of the 48 kHz signal, scaled so its envelope peaks at 1, as a
/// data encoder's audio does (peak 1 at 0 dB is full drive: `DataReq::audio`). V1: `rade_tx`'s clipper holds the
/// modem's envelope at 1 at 8 kHz (RMS 0.92: 0.7 dB PAPR), but between those samples the clipped signal peaks up to
/// ~1.2 once filtered back to 48 kHz, which this takes off.
pub const PEAK: f32 = 0.84;
/// V2's: nothing clips it (RMS 0.69, peaks about 1.0 at 8 kHz, 3.3 dB PAPR), and between samples it peaks a little
/// higher at 48 kHz (1.06, measured: `v2_peaks_at_one`).
pub const PEAK_V2: f32 = 0.935;

/// The scale for `version`'s modem audio (`PEAK`, `PEAK_V2`).
pub fn peak(version: rade::Version) -> f32 {
    match version {
        rade::Version::V1 => PEAK,
        rade::Version::V2 => PEAK_V2,
    }
}

/// The 48 → 16 kHz filter: taps, and its cutoff (the encoder's speech is 16 kHz).
const DOWN_TAPS: usize = 145;
const DOWN_CUT_HZ: f32 = 7_200.0;
/// The 8 → 48 kHz filter: taps per phase (6 phases), and its cutoff (the signal is under 2.4 kHz; the first image
/// starts at 5.75 kHz).
const UP_PER_PHASE: usize = 13;
const UP_CUT_HZ: f32 = 4_000.0;

/// The chain's settings for the modem signal: flat (data), its passband, a varying envelope (peaks at the ALC's
/// ceiling, as voice); `mode` DigU or DigL, the sideband (FreeDV's: LSB below 10 MHz but 60 m).
pub fn chain_params(mode: dsp::tx::TxMode) -> TxParams {
    let mut p = TxParams::data(mode);
    p.low_hz = LO_HZ;
    p.high_hz = HI_HZ;
    p.constant_envelope = false;
    p
}

/// The front's reading of one block.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrontMeters {
    /// The microphone's peak after the mic gain, dBFS.
    pub mic_dbfs: f32,
    pub nr: InputNrMeter,
    /// The speech's peak after the EQ, dBFS.
    pub eq_dbfs: f32,
    /// The leveller's gain, dB (its most in the block; 0 off).
    pub lev_db: f32,
}

pub struct RadeTx {
    tx: rade::Tx,
    peak: f32,
    dc: Biquad,
    inr: InputNr,
    /// The EQ and the voice match's correction, and the settings they were made from.
    eq: Vec<Biquad>,
    eq_from: Option<(bool, bool, Vec<EqBand>, Vec<f32>)>,
    lev: dsp::tx::LevelStage,
    audio: Vec<f32>,
    /// The 48 → 16 kHz filter, the samples it still needs, and where the next output falls (0..3).
    down: Vec<f32>,
    down_hist: Vec<f32>,
    down_phase: usize,
    speech: Vec<i16>,
    iq: Vec<rade::Iq>,
    /// The 8 → 48 kHz filter by phase, and the complex samples it still needs.
    up: Vec<[f32; UP_PER_PHASE]>,
    up_hist: [Complex32; UP_PER_PHASE],
}

/// The modified Bessel function I0 (Kaiser's window).
fn i0(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > 1e-12 * sum {
        term *= (x / (2.0 * k)) * (x / (2.0 * k));
        sum += term;
        k += 1.0;
    }
    sum
}

/// A windowed-sinc low-pass (Kaiser, β = 8: ~80 dB down), gain 1 at DC.
fn lowpass(n: usize, cut_hz: f32, rate: f32) -> Vec<f32> {
    let fc = cut_hz as f64 / rate as f64;
    let m = (n - 1) as f64;
    let beta = 8.0;
    let mut h: Vec<f64> = (0..n)
        .map(|i| {
            let t = i as f64 - m / 2.0;
            let sinc = if t == 0.0 {
                2.0 * fc
            } else {
                (2.0 * std::f64::consts::PI * fc * t).sin() / (std::f64::consts::PI * t)
            };
            let r = 2.0 * i as f64 / m - 1.0;
            sinc * i0(beta * (1.0 - r * r).max(0.0).sqrt()) / i0(beta)
        })
        .collect();
    let s: f64 = h.iter().sum();
    h.iter_mut().for_each(|v| *v /= s);
    h.into_iter().map(|v| v as f32).collect()
}

impl RadeTx {
    /// A transmitter of `version`; None only if there's no memory for the encoder.
    pub fn new(version: rade::Version) -> Option<RadeTx> {
        let up_taps = lowpass(6 * UP_PER_PHASE, UP_CUT_HZ, 48_000.0);
        // (phase k: taps k, k+6, ...; each phase's gain 1, so the zeros stuffed between samples cost nothing)
        let up = (0..6)
            .map(|k| {
                let mut p = [0f32; UP_PER_PHASE];
                for (j, v) in p.iter_mut().enumerate() {
                    *v = up_taps[j * 6 + k] * 6.0;
                }
                p
            })
            .collect();
        Some(RadeTx {
            tx: rade::Tx::new(version)?,
            peak: peak(version),
            dc: Biquad::highpass(20.0, std::f32::consts::FRAC_1_SQRT_2),
            inr: InputNr::new(),
            eq: Vec::new(),
            eq_from: None,
            lev: dsp::tx::LevelStage::new(),
            audio: vec![0.0; BLOCK],
            down: lowpass(DOWN_TAPS, DOWN_CUT_HZ, 48_000.0),
            down_hist: vec![0.0; DOWN_TAPS - 1],
            down_phase: 0,
            speech: Vec::with_capacity(BLOCK / 3),
            iq: Vec::new(),
            up,
            up_hist: [Complex32::default(); UP_PER_PHASE],
        })
    }

    /// Which RADE it sends.
    pub fn version(&self) -> rade::Version {
        self.tx.version()
    }

    /// The start of an over: the speech of one cut short dropped, the filters cleared (the encoder's own state, and
    /// Input NR's knowledge of the room, carry on, as FreeDV's do), and the callsign it sends (V1 at its end, V2
    /// through it from its first frame).
    pub fn start(&mut self, call: &str) -> Result<(), rade::CallsignError> {
        self.tx.set_callsign(call)?;
        self.tx.discard();
        self.down_hist.fill(0.0);
        self.down_phase = 0;
        self.lev = dsp::tx::LevelStage::new();
        self.up_hist = [Complex32::default(); UP_PER_PHASE];
        Ok(())
    }

    /// The last block as the front made it (after the EQ and the leveller), 48 kHz: what the encoder took.
    pub fn speech(&self) -> [f32; BLOCK] {
        let mut b = [0f32; BLOCK];
        b.copy_from_slice(&self.audio[..BLOCK]);
        b
    }

    /// The microphone in hand that hasn't made a modem frame yet, 48 kHz samples (the filter's own delay aside).
    pub fn pending(&self) -> usize {
        self.tx.pending() * 3
    }

    /// The callsign set (for the log).
    pub fn call(&self) -> Option<&str> {
        self.tx.call()
    }

    /// 20 ms of microphone (48 kHz, −1..1) in; each modem frame it completes appended to `out` as 48 kHz audio
    /// (V1 5760 samples, V2 1920; peaks at `PEAK`). `p`: the profile's mic gain and Input NR; `nr`: Input NR may run (the
    /// microphone, not a test tone).
    pub fn push(&mut self, mic: &[f32], p: &TxParams, nr: bool, out: &mut Vec<f32>) -> FrontMeters {
        assert_eq!(mic.len(), BLOCK);
        let g = 10f32.powf(p.mic_gain_db.clamp(-20.0, 40.0) / 20.0);
        let mut peak = 0f32;
        for (a, &x) in self.audio.iter_mut().zip(mic) {
            *a = self.dc.run(x) * g;
            peak = peak.max(a.abs());
        }
        let m = self.inr.process(&mut self.audio, &p.input_nr, p.input_nr.on && nr);
        self.eq_follow(p);
        for b in self.eq.iter_mut() {
            for a in self.audio.iter_mut() {
                *a = b.run(*a);
            }
        }
        let eq_peak = self.audio.iter().fold(0f32, |m, v| m.max(v.abs()));
        // The leveller: the encoder codes the speech's loudness, so the far end hears the level that goes in; the
        // voice chain's leveller brings it up as it does SSB's, its target LEV_HEADROOM_DB lower (the decoder's
        // speech peaks higher than what went in: at the voice chain's target it clipped now and then).
        let lk = dsp::tx::LevelCoefs::of(&dsp::tx::Leveller {
            target_dbfs: p.leveller.target_dbfs - LEV_HEADROOM_DB,
            ..p.leveller
        });
        let mut lev_db = 0f32;
        for a in self.audio.iter_mut() {
            *a = self.lev.run(*a, &lk);
            lev_db = lev_db.max(if p.leveller.on { 20.0 * self.lev.gain.log10() } else { 0.0 });
        }
        // 48 → 16 kHz.
        self.speech.clear();
        self.down_hist.extend_from_slice(&self.audio);
        let n = self.down.len();
        let mut i = self.down_phase;
        while i + n <= self.down_hist.len() {
            let s: f32 = self.down_hist[i..i + n].iter().zip(&self.down).map(|(x, h)| x * h).sum();
            self.speech.push((s * 32_767.0).round().clamp(-32_767.0, 32_767.0) as i16);
            i += 3;
        }
        let keep = self.down_hist.len() - (n - 1);
        self.down_phase = i - keep;
        self.down_hist.drain(..keep);
        self.iq.clear();
        self.tx.push(&self.speech, &mut self.iq);
        self.modem(out);
        FrontMeters {
            mic_dbfs: 20.0 * peak.max(1e-6).log10(),
            nr: m,
            eq_dbfs: 20.0 * eq_peak.max(1e-6).log10(),
            lev_db,
        }
    }

    /// The EQ as the settings have it (the voice match's correction first, as in the voice chain): retuned in place
    /// when only the gains change, so a tweak while talking doesn't click.
    fn eq_follow(&mut self, p: &TxParams) {
        let key = (p.eq_on, p.eq_graphic, p.eq.clone(), p.voice_eq.clone());
        if self.eq_from.as_ref() == Some(&key) {
            return;
        }
        let mut bands = Vec::new();
        if p.voice_eq.len() == dsp::eq::GRAPHIC_HZ.len() {
            bands.extend(dsp::eq::graphic(&p.voice_eq));
        }
        if p.eq_on {
            if p.eq_graphic {
                bands.extend(dsp::eq::graphic(&p.eq.iter().map(|b| b.gain_db).collect::<Vec<_>>()));
            } else {
                bands.extend(dsp::eq::clamp_bands(&p.eq));
            }
        }
        let new: Vec<Biquad> = bands.iter().map(|b| b.biquad(48_000.0)).collect();
        if new.len() == self.eq.len() {
            for (c, n) in self.eq.iter_mut().zip(new) {
                c.retune(n);
            }
        } else {
            self.eq = new;
        }
        self.eq_from = Some(key);
    }

    /// The end of an over: the speech in hand completed with silence into a last modem frame, then the end-of-over
    /// frame (V1's with the callsign), appended to `out` as 48 kHz audio.
    pub fn finish(&mut self, out: &mut Vec<f32>) {
        self.iq.clear();
        self.tx.finish(&mut self.iq);
        self.modem(out);
    }

    /// The modem frames in `iq` to 48 kHz audio (the real part of the analytic signal).
    fn modem(&mut self, out: &mut Vec<f32>) {
        out.reserve(self.iq.len() * 6);
        let k = self.peak;
        self.up_sample(|z| out.push(z.re * k));
    }

    /// The modem frames in `iq` at 48 kHz, complex.
    fn up_sample(&mut self, mut each: impl FnMut(Complex32)) {
        for &[re, im] in &self.iq {
            self.up_hist.rotate_right(1);
            self.up_hist[0] = Complex32::new(re, im);
            for ph in &self.up {
                let mut acc = Complex32::default();
                for (z, h) in self.up_hist.iter().zip(ph) {
                    acc += z * h;
                }
                each(acc);
            }
        }
    }
}

/// The encoder on a thread of its own: a V1 modem frame takes the encoder about 12 ms on a Raspberry Pi 4, too long
/// to hold the transmitter's loop up for (the radio's FIFO ran dry, and the far end lost sync, when it did). The
/// loop hands it each microphone block and takes the modem audio when it's ready, never waiting: the lead (`tx.rs`)
/// leaves each frame about 80 ms to be made in. Each over has its own number, so what an earlier one still had in
/// hand is dropped.
pub struct Worker {
    /// Which RADE its encoder sends.
    pub version: rade::Version,
    jobs: crossbeam_channel::Sender<Job>,
    done: crossbeam_channel::Receiver<(u32, Done)>,
    over: u32,
    /// Microphone handed over (48 kHz samples) that hasn't come back as modem audio yet: in the queue, in the
    /// encoder's hands.
    pub in_flight: usize,
    /// The front's last reading.
    pub front: Option<FrontMeters>,
    /// The end of the over asked for and not yet back.
    pub finishing: bool,
}

/// Tests: how long each modem frame takes the encoder at least (µs), a slow computer's.
#[cfg(test)]
pub static SLOW_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

enum Job {
    Start(u32, String),
    Push(u32, Box<[f32; BLOCK]>, Box<TxParams>, bool),
    Finish(u32),
}

/// What comes back.
pub enum Done {
    /// Modem audio (48 kHz, at `PEAK`; perhaps none) for one microphone block, and that block as the front made it
    /// (the speech the encoder took: for the monitor).
    Audio(Vec<f32>, FrontMeters, Box<[f32; BLOCK]>),
    /// The end of the over: the last frame and the end-of-over frame.
    Finished(Vec<f32>),
}

impl Worker {
    /// An encoder of `version`; None if there's no memory for it.
    pub fn new(version: rade::Version) -> Option<Worker> {
        let mut r = RadeTx::new(version)?;
        let (jobs, jrx) = crossbeam_channel::unbounded::<Job>();
        let (dtx, done) = crossbeam_channel::unbounded();
        std::thread::Builder::new()
            .name("rade-tx".into())
            .spawn(move || {
                let mut over = 0;
                for j in jrx {
                    match j {
                        Job::Start(n, call) => {
                            over = n;
                            if let Err(e) = r.start(&call) {
                                tracing::warn!("RADE: callsign {call:?}: {e}");
                            }
                        }
                        Job::Push(n, mic, p, nr) if n == over => {
                            let mut out = Vec::new();
                            let f = r.push(&mic[..], &p, nr, &mut out);
                            #[cfg(test)]
                            if !out.is_empty() {
                                std::thread::sleep(std::time::Duration::from_micros(
                                    SLOW_US.load(std::sync::atomic::Ordering::Relaxed),
                                ));
                            }
                            let _ = dtx.send((n, Done::Audio(out, f, Box::new(r.speech()))));
                        }
                        Job::Finish(n) if n == over => {
                            let mut out = Vec::new();
                            r.finish(&mut out);
                            let _ = dtx.send((n, Done::Finished(out)));
                        }
                        _ => {}
                    }
                }
            })
            .ok()?;
        Some(Worker { version, jobs, done, over: 0, in_flight: 0, front: None, finishing: false })
    }

    /// A new over, its callsign.
    pub fn start(&mut self, call: &str) {
        self.over = self.over.wrapping_add(1);
        (self.in_flight, self.front, self.finishing) = (0, None, false);
        let _ = self.jobs.send(Job::Start(self.over, call.to_string()));
    }

    /// The over stopped short: nothing more of it comes back.
    pub fn drop_over(&mut self) {
        self.over = self.over.wrapping_add(1);
        (self.in_flight, self.finishing) = (0, false);
    }

    pub fn push(&mut self, mic: &[f32; BLOCK], p: &TxParams, nr: bool) {
        self.in_flight += BLOCK;
        let _ = self.jobs.send(Job::Push(self.over, Box::new(*mic), Box::new(p.clone()), nr));
    }

    pub fn finish(&mut self) {
        self.finishing = true;
        let _ = self.jobs.send(Job::Finish(self.over));
    }

    /// What's come back for this over, without waiting.
    pub fn take(&mut self) -> Option<Done> {
        loop {
            let (n, d) = self.done.try_recv().ok()?;
            if n != self.over {
                continue;
            }
            match &d {
                Done::Audio(a, f, _) => {
                    // (a frame back is six blocks' worth in V1, two in V2: the speech still in the encoder stays
                    // counted)
                    self.in_flight = self.in_flight.saturating_sub(a.len());
                    self.front = Some(*f);
                }
                Done::Finished(_) => {
                    self.finishing = false;
                    self.in_flight = 0;
                }
            }
            return Some(d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tone's gain through a filter, dB.
    fn gain_db(h: &[f32], f: f32, rate: f32) -> f32 {
        let (mut re, mut im) = (0f64, 0f64);
        for (i, &v) in h.iter().enumerate() {
            let w = 2.0 * std::f64::consts::PI * f as f64 / rate as f64 * i as f64;
            re += v as f64 * w.cos();
            im -= v as f64 * w.sin();
        }
        (20.0 * (re * re + im * im).sqrt().log10()) as f32
    }

    /// Speech-like test audio: a few harmonics of a moving pitch, syllables, at about −12 dBFS.
    fn voice(n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| {
                let t = i as f32 / 48_000.0;
                let f0 = 120.0 + 30.0 * (t * 1.3).sin();
                let env = (0.5 - 0.5 * (t * 2.0 * std::f32::consts::PI * 3.0).cos()).powf(0.5);
                let s: f32 = (1..12).map(|k| (2.0 * std::f32::consts::PI * f0 * k as f32 * t).sin() / k as f32).sum();
                0.12 * env * s
            })
            .collect()
    }

    #[test]
    fn the_resampling_filters() {
        let d = lowpass(DOWN_TAPS, DOWN_CUT_HZ, 48_000.0);
        // (speech kept to 7 kHz; above 8.8 kHz, what would fold back into 16 kHz's band, gone)
        for f in [100.0, 1_000.0, 3_000.0, 6_000.0] {
            assert!(gain_db(&d, f, 48_000.0).abs() < 0.1, "{f} Hz");
        }
        for f in [8_800.0, 10_000.0, 15_000.0, 20_000.0] {
            assert!(gain_db(&d, f, 48_000.0) < -70.0, "{f} Hz: {}", gain_db(&d, f, 48_000.0));
        }
        let u = lowpass(6 * UP_PER_PHASE, UP_CUT_HZ, 48_000.0);
        // (the modem's 600–2400 Hz flat; its images, from 5.75 kHz, gone)
        for f in [0.0, 600.0, 1_500.0, 2_400.0] {
            assert!(gain_db(&u, f, 48_000.0).abs() < 0.1, "{f} Hz: {}", gain_db(&u, f, 48_000.0));
        }
        for f in [5_750.0, 8_000.0, 10_250.0, 16_000.0] {
            assert!(gain_db(&u, f, 48_000.0) < -60.0, "{f} Hz: {}", gain_db(&u, f, 48_000.0));
        }
    }

    /// 120 ms of microphone makes one modem frame, 5760 samples at 48 kHz: every sixth block; its peaks at `PEAK`
    /// or a hair over (the filter), its energy between 600 and 2400 Hz.
    #[test]
    fn microphone_in_modem_out() {
        let mut r = RadeTx::new(rade::Version::V1).unwrap();
        r.start("M9PSY").unwrap();
        let p = TxParams::data(dsp::tx::TxMode::DigU);
        let mic = voice(BLOCK * 60);
        let mut out = Vec::new();
        let mut made = vec![];
        for b in mic.chunks(BLOCK) {
            let before = out.len();
            r.push(b, &p, false, &mut out);
            made.push(out.len() - before);
        }
        // (a frame from every sixth block, the first once 120 ms is in)
        assert_eq!(made.iter().filter(|&&n| n > 0).count(), 10);
        assert!(made.iter().all(|&n| n == 0 || n == 5_760), "{made:?}");
        // the end: the speech in hand completed, then the end-of-over frame (1152 at 8 kHz)
        r.push(&mic[..BLOCK], &p, false, &mut out);
        let before = out.len();
        r.finish(&mut out);
        assert_eq!(out.len() - before, 5_760 + 1_152 * 6);
        // (nothing in hand: the end-of-over frame alone)
        let before = out.len();
        r.finish(&mut out);
        assert_eq!(out.len() - before, 1_152 * 6);
    }

    /// Through the chain as the transmitter runs it (`chain_params`: flat, 600–2400 Hz, a varying envelope) at
    /// the data encoders' level (peak 1 × −6 dB). `rade_tx` clips after its own band-pass, as FreeDV sends it, and
    /// the chain's filter takes that clipping's spread off (outside the passband 40 dB down), which brings peaks back:
    /// 4.2 dB PAPR. Its peaks reach the ALC's ceiling (−0.2 dBFS) and the look-ahead ALC takes about a dB off the
    /// highest, as it does voice's: the average about −4.4 dBFS, a full signal (FreeDV's own sends about half scale).
    #[test]
    fn through_the_chain() {
        let mut r = RadeTx::new(rade::Version::V1).unwrap();
        r.start("M9PSY").unwrap();
        let p = TxParams::data(dsp::tx::TxMode::DigU);
        let mut audio = Vec::new();
        for b in voice(BLOCK * 500).chunks(BLOCK) {
            r.push(b, &p, false, &mut audio);
        }
        let mut cp = chain_params(dsp::tx::TxMode::DigU);
        cp.mic_gain_db = 0.0;
        let mut chain = dsp::tx::TxChain::new(cp);
        chain.start();
        let (mut z, mut alc) = (Vec::new(), 0f32);
        for b in audio.chunks_exact(BLOCK) {
            let x: Vec<f32> = b.iter().map(|v| v * 0.5).collect();
            let m = chain.process(&x, &mut z);
            alc = alc.min(m.alc_db);
        }
        let z = &z[48_000..];
        let peak = z.iter().map(|v| v.norm()).fold(0f32, f32::max);
        let rms = (z.iter().map(|v| v.norm_sqr() as f64).sum::<f64>() / z.len() as f64).sqrt() as f32;
        let db = |v: f32| 20.0 * v.log10();
        let (mut inside, mut outside) = (0f64, 0f64);
        for f in (-3_000..6_000).step_by(50) {
            let (mut re, mut im) = (0f64, 0f64);
            for (i, v) in z[..24_000].iter().enumerate() {
                let w = -2.0 * std::f64::consts::PI * f as f64 / 48_000.0 * i as f64;
                re += v.re as f64 * w.cos() - v.im as f64 * w.sin();
                im += v.re as f64 * w.sin() + v.im as f64 * w.cos();
            }
            let e = re * re + im * im;
            if (500..=2_500).contains(&f) { inside += e } else { outside += e }
        }
        let oob = 10.0 * (outside / inside).log10();
        eprintln!(
            "chain out: peak {:.2} dBFS, rms {:.2} dBFS, PAPR {:.2} dB, ALC {:.2} dB, outside {:.1} dB",
            db(peak),
            db(rms),
            db(peak / rms),
            alc,
            oob
        );
        assert!(db(peak) > -0.6 && db(peak) <= -0.1, "peak {:.2} dBFS", db(peak));
        assert!(alc > -1.6, "ALC {alc:.2} dB");
        assert!(db(rms) > -5.0, "rms {:.2} dBFS", db(rms));
        assert!(db(peak / rms) < 4.8, "PAPR {:.2}", db(peak / rms));
        assert!(oob < -40.0, "outside {oob:.1} dB");
    }

    /// The modem's complex envelope at 48 kHz, before the scale: its peak over ten seconds of speech.
    fn envelope_peak(version: rade::Version) -> f32 {
        let mut r = RadeTx::new(version).unwrap();
        r.start("M9PSY").unwrap();
        let p = TxParams::data(dsp::tx::TxMode::DigU);
        let mut all = Vec::new();
        let mut out = Vec::new();
        for b in voice(BLOCK * 500).chunks(BLOCK) {
            r.push(b, &p, false, &mut out);
            all.extend_from_slice(&r.iq);
        }
        r.finish(&mut out);
        all.extend_from_slice(&r.iq);
        // (the same filter, from the start, over every frame made)
        let mut u = RadeTx::new(version).unwrap();
        u.iq = all;
        let mut peak = 0f32;
        u.up_sample(|z| peak = peak.max(z.norm()));
        peak
    }

    /// Scaled, V2's modem audio peaks at 1 (within 3 %, never over). (V1's clipped envelope, between its 8 kHz
    /// samples, overshoots by more here and there: its scale takes off the usual ~1.2, the ALC the rest.)
    #[test]
    fn v2_peaks_at_one() {
        let v1 = envelope_peak(rade::Version::V1);
        let e = envelope_peak(rade::Version::V2);
        eprintln!("envelope peak: V1 {v1:.3} unscaled, {:.3} scaled; V2 {e:.3}, {:.3}", v1 * PEAK, e * PEAK_V2);
        assert!(e * PEAK_V2 <= 1.0 && e * PEAK_V2 > 0.97, "{e}");
    }

    /// V2: 40 ms of microphone makes one modem frame, 1920 samples at 48 kHz: every second block; the end of the
    /// over the speech in hand completed, then V2's end-of-over frame (960 at 8 kHz). Callsigns up to 32 characters.
    #[test]
    fn v2_microphone_in_modem_out() {
        let mut r = RadeTx::new(rade::Version::V2).unwrap();
        assert_eq!(r.version(), rade::Version::V2);
        assert!(r.start(&"A".repeat(33)).is_err());
        r.start("m9psy/portable").unwrap();
        assert_eq!(r.call(), Some("M9PSY/PORTABLE"));
        let p = TxParams::data(dsp::tx::TxMode::DigU);
        let mic = voice(BLOCK * 60);
        let mut out = Vec::new();
        let mut made = vec![];
        for b in mic.chunks(BLOCK) {
            let before = out.len();
            r.push(b, &p, false, &mut out);
            made.push(out.len() - before);
        }
        assert_eq!(made.iter().filter(|&&n| n > 0).count(), 30);
        assert!(made.iter().all(|&n| n == 0 || n == 1_920), "{made:?}");
        r.push(&mic[..BLOCK], &p, false, &mut out);
        let before = out.len();
        r.finish(&mut out);
        assert_eq!(out.len() - before, 1_920 + 960 * 6);
    }

    /// V2 through the chain as V1 above: no clipper before it, so its peaks are the modem's own (3.5 dB PAPR out of
    /// the chain), at the chain's −1.5 dBFS for a varying envelope, and the ALC doesn't touch them; the average
    /// about −5.1 dBFS, 0.7 dB under V1's (whose peaks the ALC takes about a dB off); outside the passband 40 dB down.
    #[test]
    fn v2_through_the_chain() {
        let mut r = RadeTx::new(rade::Version::V2).unwrap();
        r.start("M9PSY").unwrap();
        let p = TxParams::data(dsp::tx::TxMode::DigU);
        let mut audio = Vec::new();
        for b in voice(BLOCK * 500).chunks(BLOCK) {
            r.push(b, &p, false, &mut audio);
        }
        let mut cp = chain_params(dsp::tx::TxMode::DigU);
        cp.mic_gain_db = 0.0;
        let mut chain = dsp::tx::TxChain::new(cp);
        chain.start();
        let (mut z, mut alc) = (Vec::new(), 0f32);
        for b in audio.chunks_exact(BLOCK) {
            let x: Vec<f32> = b.iter().map(|v| v * 0.5).collect();
            let m = chain.process(&x, &mut z);
            alc = alc.min(m.alc_db);
        }
        let z = &z[48_000..];
        let peak = z.iter().map(|v| v.norm()).fold(0f32, f32::max);
        let rms = (z.iter().map(|v| v.norm_sqr() as f64).sum::<f64>() / z.len() as f64).sqrt() as f32;
        let db = |v: f32| 20.0 * v.log10();
        let (mut inside, mut outside) = (0f64, 0f64);
        for f in (-3_000..6_000).step_by(50) {
            let (mut re, mut im) = (0f64, 0f64);
            for (i, v) in z[..24_000].iter().enumerate() {
                let w = -2.0 * std::f64::consts::PI * f as f64 / 48_000.0 * i as f64;
                re += v.re as f64 * w.cos() - v.im as f64 * w.sin();
                im += v.re as f64 * w.sin() + v.im as f64 * w.cos();
            }
            let e = re * re + im * im;
            if (500..=2_500).contains(&f) { inside += e } else { outside += e }
        }
        let oob = 10.0 * (outside / inside).log10();
        eprintln!(
            "V2 chain out: peak {:.2} dBFS, rms {:.2} dBFS, PAPR {:.2} dB, ALC {:.2} dB, outside {:.1} dB",
            db(peak),
            db(rms),
            db(peak / rms),
            alc,
            oob
        );
        assert!(db(peak) > -1.8 && db(peak) <= -0.1, "peak {:.2} dBFS", db(peak));
        assert!(alc > -1.0, "ALC {alc:.2} dB");
        assert!(db(rms) > -6.0, "rms {:.2} dBFS", db(rms));
        assert!(oob < -40.0, "outside {oob:.1} dB");
    }

    /// The callsign is checked as the over starts, and the mic gain and Input NR are the profile's.
    #[test]
    fn the_callsign_and_the_front() {
        let mut r = RadeTx::new(rade::Version::V1).unwrap();
        assert!(r.start("").is_err() && r.start("M9PSY/PORTABLE").is_err() && r.start("M9 PSY").is_err());
        r.start("m9psy").unwrap();
        assert_eq!(r.call(), Some("M9PSY"));
        let mut p = TxParams::data(dsp::tx::TxMode::DigU);
        let mic = voice(BLOCK);
        let mut out = Vec::new();
        let a = r.push(&mic, &p, false, &mut out);
        p.mic_gain_db = 6.0;
        let b = r.push(&mic, &p, false, &mut out);
        assert!((b.mic_dbfs - a.mic_dbfs - 6.0).abs() < 0.5, "{} {}", a.mic_dbfs, b.mic_dbfs);
        assert_eq!(b.nr.reduction_db, 0.0);
        // (the EQ: a band's boost there in what the encoder hears, and gone again when it's off)
        p.mic_gain_db = 0.0;
        p.eq_on = true;
        p.eq_graphic = false;
        p.eq = vec![EqBand::peak(1_000.0, 12.0, 1.0)];
        let tone: Vec<f32> =
            (0..BLOCK).map(|i| 0.1 * (2.0 * std::f32::consts::PI * 1_000.0 * i as f32 / 48_000.0).sin()).collect();
        let level = |r: &mut RadeTx, p: &TxParams| {
            let mut out = Vec::new();
            for _ in 0..5 {
                r.push(&tone, p, false, &mut out);
            }
            r.audio.iter().fold(0f32, |m, v| m.max(v.abs()))
        };
        let boosted = level(&mut r, &p);
        p.eq_on = false;
        let flat = level(&mut r, &p);
        assert!((20.0 * (boosted / flat).log10() - 12.0).abs() < 1.0, "{boosted} {flat}");
        // (the leveller: quiet speech brought up to its target less the headroom, the gain metered; off, as it came)
        assert!(!p.leveller.on);
        p.leveller =
            dsp::tx::Leveller { on: true, target_dbfs: -6.0, max_gain_db: 18.0, decay_ms: 500.0, freeze_dbfs: -50.0 };
        let mut out = Vec::new();
        let mut f = r.push(&tone, &p, false, &mut out);
        for _ in 0..40 {
            f = r.push(&tone, &p, false, &mut out);
        }
        let peak = 20.0 * r.audio.iter().fold(0f32, |m, v| m.max(v.abs())).log10();
        assert!((peak + 9.0).abs() < 0.5 && (f.lev_db - 11.0).abs() < 0.5, "{peak} {}", f.lev_db);
        p.leveller.on = false;
        let f = r.push(&tone, &p, false, &mut out);
        assert_eq!(f.lev_db, 0.0);
    }

    /// What goes on the air, for the page's decoder to read back (`HL2_RADE_OUT=file`: 8 kHz f32, the chain's I/Q
    /// demodulated as USB, as a receiver hears it; ten seconds of speech, then the end of the over).
    #[test]
    fn on_the_air_for_the_decoder() {
        let Ok(path) = std::env::var("HL2_RADE_OUT") else { return };
        let mut r = RadeTx::new(rade::Version::V1).unwrap();
        r.start("M9PSY").unwrap();
        let mut p = TxParams::data(dsp::tx::TxMode::DigU);
        // (`HL2_RADE_IN=file`: the microphone from a file, 48 kHz f32, in place of the made-up voice;
        // `HL2_RADE_GAIN_DB`: the mic gain; `HL2_RADE_LEV`: the leveller on, as the voice chain has it)
        let mic = match std::env::var("HL2_RADE_IN") {
            Ok(f) => {
                let b = std::fs::read(f).unwrap();
                let mut v: Vec<f32> = b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
                v.resize(v.len().div_ceil(BLOCK) * BLOCK, 0.0);
                v
            }
            Err(_) => voice(BLOCK * 500),
        };
        p.mic_gain_db = std::env::var("HL2_RADE_GAIN_DB").ok().and_then(|v| v.parse().ok()).unwrap_or(0.0);
        if std::env::var("HL2_RADE_LEV").is_ok() {
            p.leveller = TxParams::full(dsp::tx::TxMode::DigU).leveller;
            p.leveller.on = true;
        }
        let mut audio = vec![0f32; 48_000 / 2];
        for b in mic.chunks(BLOCK) {
            r.push(b, &p, false, &mut audio);
        }
        r.finish(&mut audio);
        audio.resize(audio.len().div_ceil(BLOCK) * BLOCK + 48_000, 0.0);
        // (`HL2_RADE_LSB`: below the carrier, demodulated as LSB)
        let lsb = std::env::var("HL2_RADE_LSB").is_ok();
        let mut chain =
            dsp::tx::TxChain::new(chain_params(if lsb { dsp::tx::TxMode::DigL } else { dsp::tx::TxMode::DigU }));
        chain.start();
        let mut z = Vec::new();
        for b in audio.chunks_exact(BLOCK) {
            let x: Vec<f32> = b.iter().map(|v| v * 0.5).collect();
            chain.process(&x, &mut z);
        }
        // (only its side: the analytic signal shifted so that side's 0–4 kHz is centred on 0, low-passed to ±2 kHz,
        // shifted back; the real part is the audio; to 8 kHz)
        let sign = if lsb { -1.0 } else { 1.0 };
        let h = lowpass(6 * UP_PER_PHASE * 2 + 1, 1_900.0, 48_000.0);
        let mut ph = 0f64;
        let shifted: Vec<Complex32> = z
            .iter()
            .map(|v| {
                ph += 2.0 * std::f64::consts::PI * 2_000.0 / 48_000.0;
                v * Complex32::from_polar(1.0, -(sign * ph) as f32)
            })
            .collect();
        let mut ph = 0f64;
        let re: Vec<f32> = (0..shifted.len() - h.len())
            .map(|i| {
                ph += 2.0 * std::f64::consts::PI * 2_000.0 / 48_000.0;
                let f: Complex32 = shifted[i..i + h.len()].iter().zip(&h).map(|(x, k)| x * k).sum();
                (f * Complex32::from_polar(1.0, (sign * (ph + 0.0)) as f32)).re * 2.0
            })
            .collect();
        let h = lowpass(6 * UP_PER_PHASE, 3_600.0, 48_000.0);
        let out: Vec<u8> = (0..(re.len() - h.len()) / 6)
            .map(|i| re[i * 6..i * 6 + h.len()].iter().zip(&h).map(|(x, k)| x * k).sum::<f32>())
            .flat_map(|v| v.to_le_bytes())
            .collect();
        std::fs::write(path, out).unwrap();
    }

    /// Cheap enough for a Pi 4 (`HL2_BENCH=1 cargo test --release -p engine radetx -- --nocapture`).
    #[test]
    fn bench() {
        if std::env::var("HL2_BENCH").is_err() {
            return;
        }
        let mut r = RadeTx::new(rade::Version::V1).unwrap();
        r.start("M9PSY").unwrap();
        let p = TxParams::data(dsp::tx::TxMode::DigU);
        let mic = voice(BLOCK * 500);
        let mut out = Vec::new();
        let t = std::time::Instant::now();
        for b in mic.chunks(BLOCK) {
            out.clear();
            r.push(b, &p, false, &mut out);
        }
        let s = t.elapsed().as_secs_f64();
        eprintln!("radetx: {:.1} % of a core ({:.2} s for 10 s)", s / 10.0 * 100.0, s);
    }
}
