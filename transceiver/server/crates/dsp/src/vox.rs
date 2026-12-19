//! VOX's ear: the microphone as the transmit chain's front would leave it (DC block, mic gain, Input NR, the noise
//! gate: stages 0 to 2b, in the chain's order and with its settings), measured as VOX reads a frame (the loudest
//! 5 ms RMS, read as a sine's peak in dBFS). So VOX keys on what would go out: room noise Input NR takes out, or
//! that the gate holds down, doesn't key it.
//!
//! The level is given back before the mic gain (the page's VOX threshold is in those units, as it always was): with
//! Input NR and the gate both off it is the frame's own level. It runs beside the chain, not in it: between overs
//! (VOX listening, nothing on the air) as well as during them, its own state carried from frame to frame.

use crate::gate::{Gate, GateParams};
use crate::input_nr::InputNr;
use crate::tx::{Biquad, TxParams};
use inputnr::FRAME;

/// One frame's reading.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoxReading {
    /// The loudest 5 ms after Input NR and the gate, dBFS, before the mic gain.
    pub level_dbfs: f32,
    /// The gate open for any of the frame (true while it's off).
    pub gate_open: bool,
    /// The gate's detector, its loudest level (dBFS, after the mic gain, as the gate's own meter).
    pub gate_dbfs: f32,
    /// How many frames late the audio measured is (Input NR's and the gate's delays, rounded up): it began in the
    /// frame this many before the one given.
    pub lag_frames: u32,
}

pub struct VoxMeter {
    dc: Biquad,
    inr: InputNr,
    gate: Gate,
    buf: Vec<f32>,
}

impl Default for VoxMeter {
    fn default() -> Self {
        Self::new()
    }
}

/// A frame's VOX level: the loudest 5 ms RMS in it (240 samples), dBFS, +3.01 so a sine reads its peak (as the
/// page's mic meter does).
pub fn vox_level(x: &[f32]) -> f32 {
    let best = x.chunks_exact(240).map(|w| w.iter().map(|v| v * v).sum::<f32>() / 240.0).fold(0f32, f32::max);
    10.0 * best.max(1e-12).log10() + 3.01
}

impl VoxMeter {
    pub fn new() -> VoxMeter {
        VoxMeter {
            dc: Biquad::highpass(20.0, std::f32::consts::FRAC_1_SQRT_2),
            inr: InputNr::new(),
            gate: Gate::new(&GateParams::default()),
            buf: Vec::new(),
        }
    }

    /// Whether VOX needs this at all with these settings: Input NR or the gate on, in a voice mode (otherwise the
    /// frame's own level is the same thing, and the page reads it without asking).
    pub fn wanted(p: &TxParams) -> bool {
        !p.mode.is_data() && (p.input_nr.on || p.gate.on)
    }

    /// One frame of the microphone (−1..1, 48 kHz), with the transmitter's settings now.
    pub fn process(&mut self, mic: &[f32], p: &TxParams) -> VoxReading {
        let data = p.mode.is_data();
        let gain_db = p.mic_gain_db.clamp(-20.0, 40.0);
        let g = 10f32.powf(gain_db / 20.0);
        // (Input NR takes whole 10 ms frames: anything over is padded with silence, and dropped after)
        let n = mic.len();
        self.buf.clear();
        self.buf.extend(mic.iter().map(|&x| self.dc.run(x) * g));
        self.buf.resize(n.div_ceil(FRAME) * FRAME, 0.0);
        let active = p.input_nr.on && !data;
        self.inr.process(&mut self.buf, &p.input_nr, active);
        let gp = if data { GateParams { on: false, ..p.gate } } else { p.gate };
        let gm = self.gate.process(&mut self.buf, &gp);
        self.buf.truncate(n);
        let lag = InputNr::delay_for(active) + self.gate.delay();
        VoxReading {
            level_dbfs: vox_level(&self.buf) - gain_db,
            gate_open: gm.open || !gp.on,
            gate_dbfs: gm.level_dbfs,
            lag_frames: if n == 0 { 0 } else { lag.div_ceil(n) as u32 },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tx::{BLOCK, RATE, TxChain, TxMeters, TxMode};

    fn tone(f: f32, amp: f32, n: usize) -> Vec<f32> {
        (0..n).map(|i| amp * (2.0 * std::f32::consts::PI * f * i as f32 / RATE).sin()).collect()
    }

    /// Room noise (white, ±`amp`), steady: what Input NR is for.
    fn noise(amp: f32, n: usize) -> Vec<f32> {
        let mut seed = 7u32;
        (0..n)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 2.0 * amp
            })
            .collect()
    }

    /// A voice profile with Input NR and the gate as given (the gate at −45 dBFS).
    fn params(nr: bool, gate: bool) -> TxParams {
        let mut p = TxParams::full(TxMode::Usb);
        p.input_nr.on = nr;
        p.gate = GateParams { on: gate, threshold_dbfs: -45.0, ..Default::default() };
        p
    }

    fn readings(p: &TxParams, x: &[f32]) -> Vec<VoxReading> {
        let mut v = VoxMeter::new();
        x.chunks_exact(BLOCK).map(|b| v.process(b, p)).collect()
    }

    #[test]
    fn both_off_reads_the_frame_as_it_is() {
        let p = params(false, false);
        assert!(
            !VoxMeter::wanted(&p) && VoxMeter::wanted(&params(true, false)) && VoxMeter::wanted(&params(false, true))
        );
        assert!(!VoxMeter::wanted(&TxParams {
            input_nr: params(true, true).input_nr,
            gate: params(true, true).gate,
            ..TxParams::data(TxMode::DigU)
        }));
        let x = tone(1_000.0, 0.1, 9_600);
        let r = readings(&p, &x);
        let last = r.last().unwrap();
        assert!((last.level_dbfs - -20.0).abs() < 0.2 && last.gate_open && last.lag_frames == 0, "{last:?}");
        assert!((vox_level(&x[..BLOCK]) - -20.0).abs() < 0.1);
        // The mic gain is taken back off: the same reading at +12 dB.
        let r = readings(&TxParams { mic_gain_db: 12.0, ..p.clone() }, &x);
        assert!((r.last().unwrap().level_dbfs - -20.0).abs() < 0.2);
        // Data modes: neither, whatever they say.
        let mut d = TxParams::data(TxMode::DigU);
        d.input_nr.on = true;
        d.gate = params(false, true).gate;
        let r = readings(&d, &noise(0.003, 48_000));
        assert!(r.iter().all(|r| r.gate_open && r.lag_frames == 0));
    }

    #[test]
    fn a_closed_gate_holds_the_level_down_and_says_so() {
        // Hum at −55 dBFS, under the gate's threshold: closed, the level 40 dB (its range) under the hum.
        let x = tone(1_000.0, 10f32.powf(-55.0 / 20.0), 48_000);
        let r = readings(&params(false, true), &x);
        let last = r.last().unwrap();
        assert!(
            !last.gate_open && (last.level_dbfs - -95.0).abs() < 1.0 && (last.gate_dbfs - -55.0).abs() < 1.0,
            "{last:?}"
        );
        assert_eq!(last.lag_frames, 1); // (the 10 ms look-ahead)
        // A voice over it: open, its level as it is.
        let x = tone(1_000.0, 0.1, 9_600);
        let last = *readings(&params(false, true), &x).last().unwrap();
        assert!(last.gate_open && (last.level_dbfs - -20.0).abs() < 0.5, "{last:?}");
    }

    /// The order: Input NR first, then the gate, then VOX's reading. Room noise loud enough to open the gate on its
    /// own (and over a VOX threshold of −40) is taken out by Input NR before the gate hears it: the gate stays shut
    /// and the level falls far under the threshold. A voice still comes through.
    #[test]
    fn noise_input_nr_takes_out_neither_opens_the_gate_nor_keys() {
        let x = noise(0.06, 3 * 48_000);
        let settle = 50; // (1 s: Input NR has learnt the room)
        // Without Input NR the noise opens the gate and reads over the threshold.
        let raw = readings(&params(false, true), &x);
        assert!(raw[settle..].iter().all(|r| r.gate_open && r.level_dbfs > -40.0), "{:?}", raw[settle]);
        // With it: shut, and far down.
        let nr = readings(&params(true, true), &x);
        let open = nr[settle..].iter().filter(|r| r.gate_open).count();
        let loudest = nr[settle..].iter().map(|r| r.level_dbfs).fold(-200.0, f32::max);
        assert!(open == 0 && loudest < -60.0, "{open} frames open, loudest {loudest}");
        assert_eq!(nr[settle].lag_frames, 2); // (20 ms of Input NR and 10 of look-ahead: in the frame two back)
        // Input NR alone (the gate off) brings it under the threshold too.
        let only = readings(&params(true, false), &x);
        let loudest = only[settle..].iter().map(|r| r.level_dbfs).fold(-200.0, f32::max);
        assert!(loudest < -40.0 && only.iter().all(|r| r.gate_open), "loudest {loudest}");
    }

    /// What the meter hears is what the chain's front does: the chain's own gate, run over the same noise, stays shut
    /// with Input NR on and opens without it (so the gate's place after Input NR holds on the air too).
    #[test]
    fn the_chain_gates_after_input_nr() {
        let x = noise(0.06, 3 * 48_000);
        let gate_opens = |nr: bool| {
            let mut c = TxChain::new(params(nr, true));
            let ms: Vec<TxMeters> = x.chunks_exact(BLOCK).map(|b| c.process(b, &mut Vec::new())).collect();
            ms[50..].iter().filter(|m| m.gate_open).count()
        };
        assert_eq!(gate_opens(true), 0);
        assert_eq!(gate_opens(false), x.len() / BLOCK - 50);
    }

    #[test]
    fn a_voice_keys_through_input_nr_and_the_gate_and_the_room_doesnt() {
        // A voice-like pulse train through a formant, 0.6 s on and 0.4 s off, under quiet room noise.
        let n = 4 * 48_000;
        let nz = noise(0.01, n);
        let (mut y1, mut y2, mut phase) = (0f32, 0f32, 0usize);
        let x: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / RATE;
                let period = (240.0 + 40.0 * (t * 2.0).sin()) as usize;
                phase = (phase + 1) % period;
                let e = if (t % 1.0) < 0.6 && phase == 0 { 0.4 } else { 0.0 };
                let y = e + 1.6 * y1 - 0.8 * y2;
                (y2, y1) = (y1, y);
                0.25 * y + nz[i]
            })
            .collect();
        // At a VOX threshold of −45 dBFS the room alone (−41 as it comes) would key; through Input NR and the gate
        // only the voice does. Each second's first 120 ms of voice (from the frame after it starts: the lag) open the
        // gate and read over the threshold; its gap (0.7–0.95 s) stays shut, far under it.
        let raw = readings(&params(false, false), &x);
        assert!(raw[85..97].iter().all(|r| r.level_dbfs > -45.0), "{:?}", raw[85].level_dbfs);
        let r = readings(&params(true, true), &x);
        for s in 1..4 {
            let talk = &r[s * 50 + 1..s * 50 + 7];
            let gap = &r[s * 50 + 35..s * 50 + 47];
            assert!(
                talk.iter().all(|r| r.gate_open && r.level_dbfs > -42.0),
                "second {s}: {:?}",
                talk.iter().map(|r| r.level_dbfs).collect::<Vec<_>>()
            );
            assert!(
                gap.iter().all(|r| !r.gate_open && r.level_dbfs < -60.0),
                "second {s}: {:?}",
                gap.iter().map(|r| r.level_dbfs).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn odd_lengths_are_measured_whole() {
        let p = params(true, true);
        let mut v = VoxMeter::new();
        let r = v.process(&tone(1_000.0, 0.1, 700), &p);
        assert!(r.level_dbfs.is_finite() && r.lag_frames == 3); // (1440 samples late, 700 to a frame)
        assert_eq!(v.process(&[], &p).lag_frames, 0);
    }
}
