//! Receivers on I/Q from a source other than the HL2's DDCs (a KiwiSDR's slices, a file): a stream of complex blocks
//! at any rate, centred anywhere, dated in the source's own ticks. `IqFeed` is one such stream with its receivers, as
//! a DDC window and the receivers on it are for the HL2: one forward FFT a block for all of them (`receivers::
//! block_sizes` for the rate), the noise blankers, each receiver's channel decimated as far as the rate allows and
//! resampled to its output rate (`receivers::plan`), and the same chain after it as the HL2's receivers have. Its
//! frames are 20 ms each, as the HL2's, stamped from the source's `TimeBase`.
//!
//! A source whose true rate is measured as it goes (a GPS-disciplined count of its ADC's clock) says so with
//! `set_true_rate`: the receivers' resamplers follow it without a break, so the audio comes at its rate in real time.

use crate::receivers::{AudioFrame, AudioSink, LNA_REF_DB, NbSpec, ReceiverSpec, Receivers, Stream, block_sizes};
use crate::windows::NbChain;
use dsp::fastconv::Forward;
use num_complex::Complex32;
use std::sync::Arc;

/// A source's ticks in UTC: tick `tick` was at `utc_ns` (ns since 1970), each tick `ns_per_tick` long (as measured:
/// a GPS-disciplined source's own clock).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeBase {
    pub tick: f64,
    pub utc_ns: i64,
    pub ns_per_tick: f64,
}

impl TimeBase {
    pub fn utc_ns(&self, tick: f64) -> i64 {
        self.utc_ns + ((tick - self.tick) * self.ns_per_tick).round() as i64
    }
}

/// A block's clock, from a feed to its receivers: the source's tick of the block's first output sample (at the
/// window's rate, the forward filter's delay taken off, as an HL2 window's tick is), the ticks a window sample and a
/// second (nominal), the window's true rate, and the ticks' time; for a device whose tuners share a sample count (an
/// RSPduo's), the ticks to add to give that count, and the device's gain (dB) on the samples.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SrcClock {
    pub tick: f64,
    pub per_sample: f64,
    pub tick_hz: f64,
    pub fs: f64,
    pub time: Option<TimeBase>,
    pub shared_off: Option<i64>,
    pub gain_db: Option<f32>,
}

/// A feed receiver's frames, 20 ms each: the blocks' audio (resampled, so not a whole number of frames a block)
/// gathered and cut, each frame's first sample dated from the source's ticks.
#[derive(Default)]
pub(crate) struct Framer {
    buf: Vec<f32>,
    /// The source's tick of `buf`'s first sample.
    head: f64,
    /// The next frame's `tick` (`TICK_HZ`): None, placed afresh from the source's ticks.
    next: Option<u64>,
    discontinuity: bool,
    text: String,
    rate: u32,
    channels: u8,
}

impl Framer {
    /// A block's frame in (its first sample at source tick `at`, `per_out` ticks apart); the whole frames it
    /// completes out.
    pub(crate) fn push(&mut self, mut f: AudioFrame, at: f64, per_out: f64, s: &SrcClock) -> Vec<AudioFrame> {
        let ch = f.channels.max(1) as usize;
        if f.discontinuity || f.rate != self.rate || f.channels != self.channels {
            // (what's held is from before the break: let go, and the ticks placed afresh)
            self.buf.clear();
            self.next = None;
            self.rate = f.rate;
            self.channels = f.channels;
        }
        self.discontinuity |= f.discontinuity;
        self.head = at - (self.buf.len() / ch) as f64 * per_out;
        self.buf.append(&mut f.samples);
        self.text.push_str(&std::mem::take(&mut f.cw_text));
        let len = (f.rate / 50).max(1) as usize;
        let per_tick = crate::TICK_HZ / f.rate.max(1) as u64;
        let mut out = Vec::new();
        while self.buf.len() >= len * ch {
            let head = self.head;
            let tick =
                *self.next.get_or_insert_with(|| (head / s.tick_hz * crate::TICK_HZ as f64).round().max(0.0) as u64);
            out.push(AudioFrame {
                tick,
                utc_ns: s.time.map(|t| t.utc_ns(head).max(0) as u64),
                samples: self.buf.drain(..len * ch).collect(),
                discontinuity: std::mem::take(&mut self.discontinuity),
                cw_text: std::mem::take(&mut self.text),
                ..f.clone()
            });
            self.next = Some(tick + len as u64 * per_tick);
            self.head += len as f64 * per_out;
        }
        out
    }
}

/// The longest gap in a source's samples filled with silence (s); past it (or samples going back) the stream starts
/// again.
const MAX_FILL_S: f64 = 1.0;

/// One stream of I/Q from a source, and the receivers on it.
pub struct IqFeed {
    fs: f64,
    fs_true: f64,
    n: usize,
    l: usize,
    center: f64,
    per_sample: f64,
    tick_hz: f64,
    time: Option<TimeBase>,
    shared_off: Option<i64>,
    gain_db: Option<f32>,
    fwd: Option<Forward>,
    /// The source's tick of the front end's first sample, samples in since, and the tick the next should have.
    start_tick: f64,
    fed: u64,
    next_tick: Option<f64>,
    nb: Vec<NbChain>,
    zeros: Vec<Complex32>,
    rxs: Receivers,
}

impl IqFeed {
    /// A stream at `fs` samples a second (nominal), centred on `center_hz`, its samples `ticks_per_sample` of the
    /// source's ticks apart (a KiwiSDR's slice: 2R of its ADC's clocks).
    pub fn new(fs: f64, center_hz: f64, ticks_per_sample: f64) -> IqFeed {
        let (n, l) = block_sizes(fs);
        let mut rxs = Receivers::default();
        // (no LNA ahead of it: the level's reference is the samples' own, `set_level_db` sets it)
        rxs.lna_db = LNA_REF_DB;
        // (level 0 until set: `signal_db` is the samples' own power)
        rxs.level_db = LNA_REF_DB;
        IqFeed {
            fs,
            fs_true: fs,
            n,
            l,
            center: center_hz,
            per_sample: ticks_per_sample,
            tick_hz: fs * ticks_per_sample,
            time: None,
            shared_off: None,
            gain_db: None,
            fwd: None,
            start_tick: 0.0,
            fed: 0,
            next_tick: None,
            nb: Vec::new(),
            zeros: Vec::new(),
            rxs,
        }
    }

    pub fn rate(&self) -> f64 {
        self.fs
    }

    /// The front end's FFT size and block.
    pub fn block_sizes(&self) -> (usize, usize) {
        (self.n, self.l)
    }

    pub fn center(&self) -> f64 {
        self.center
    }

    /// The source tuned elsewhere: its samples from the next pushed on are centred here (the stream starts again).
    pub fn set_center(&mut self, hz: f64) {
        if hz != self.center {
            self.center = hz;
            self.fwd = None;
        }
    }

    /// The stream's true rate, as measured: the receivers' audio follows it, without a break.
    pub fn set_true_rate(&mut self, fs: f64) {
        if fs > 0.0 {
            self.fs_true = fs;
        }
    }

    /// The source's ticks in time (None: frames carry no `utc_ns`).
    pub fn set_time(&mut self, t: Option<TimeBase>) {
        self.time = t;
    }

    /// The ticks that give a sample's number in the count the device's tuners share (an RSPduo's two: diversity lines
    /// them up by it), from the next pushed on; None: none shared.
    pub fn set_shared_off(&mut self, off: Option<i64>) {
        self.shared_off = off;
    }

    /// The device's gain (dB) on the samples from the next pushed on (diversity marks a change of it).
    pub fn set_gain_db(&mut self, db: Option<f32>) {
        self.gain_db = db;
    }

    /// dB added to the passband power (the samples' own units, full scale 1) to give `signal_db`: dBm at the antenna
    /// for a calibrated source.
    pub fn set_level_db(&mut self, db: f32) {
        // (the chain takes the LNA's gain off before adding the level, as for the radio, whose samples come after its
        // LNA: a feed has none, its receivers set at the reference, so that is put back here)
        self.rxs.level_db = db + LNA_REF_DB;
    }

    /// Transmitting: the audio faded out and the AGCs held, as the HL2's receivers are.
    pub fn set_mute(&mut self, on: bool) {
        self.rxs.mute = on;
    }

    pub fn set_receiver(&mut self, id: u32, spec: ReceiverSpec, sink: Arc<AudioSink>) {
        self.rxs.set(id, spec, sink);
        self.rxs.set_window(id, Some(0));
    }

    pub fn remove_receiver(&mut self, id: u32) {
        self.rxs.remove(id);
    }

    pub fn receivers(&mut self) -> &mut Receivers {
        &mut self.rxs
    }

    /// The source's next samples, the first at its tick `tick`. Straight on from the last, they continue the stream;
    /// a gap (up to a second) is filled with silence; anything else starts the stream again.
    pub fn push(&mut self, tick: u64, data: &[Complex32]) {
        if data.is_empty() {
            return;
        }
        let mut fresh = self.fwd.is_none();
        if let (Some(next), false) = (self.next_tick, fresh) {
            let gap = (tick as f64 - next) / self.per_sample;
            if gap >= 0.5 && gap <= self.fs * MAX_FILL_S {
                let mut z = std::mem::take(&mut self.zeros);
                z.clear();
                z.resize(gap.round() as usize, Complex32::new(0.0, 0.0));
                self.feed(&z);
                self.zeros = z;
            } else if gap.abs() >= 0.5 {
                fresh = true;
            }
        }
        if fresh {
            self.fwd = Some(Forward::new(self.fs, self.n, self.l));
            self.start_tick = tick as f64;
            self.fed = 0;
            self.nb.clear();
            self.rxs.restart_window(0);
        }
        self.feed(data);
        self.next_tick = Some(tick as f64 + data.len() as f64 * self.per_sample);
    }

    fn feed(&mut self, data: &[Complex32]) {
        let (n, l) = (self.n, self.l);
        NbChain::sync(&mut self.nb, self.rxs.blankers(0), self.fs, n, l, 0, self.fed);
        let (start, per, tick_hz, fs, time) = (self.start_tick, self.per_sample, self.tick_hz, self.fs_true, self.time);
        let (shared_off, gain_db) = (self.shared_off, self.gain_db);
        // Output sample 0 of a block is input sample block·l, less the filter's delay.
        let clock = move |f: &Forward| SrcClock {
            tick: start + ((f.block * l as u64) as f64 - ((n - l) / 2) as f64) * per,
            per_sample: per,
            tick_hz,
            fs,
            time,
            shared_off,
            gain_db,
        };
        let center = self.center;
        let pending: Vec<(NbSpec, u64)> = self.nb.iter().map(|c| (c.spec, c.ready)).collect();
        let rxs = &mut self.rxs;
        let fwd = self.fwd.as_mut().expect("a front end");
        fwd.push(data, |f| {
            let c = clock(f);
            rxs.block_from(0, Stream::Raw(&pending), center, f, c.tick.max(0.0) as u64, Some(&c));
        });
        let hold = rxs.mute;
        for c in &mut self.nb {
            c.nb.process(data, &mut c.out, hold);
            let k = c.skip.min(c.out.len());
            c.skip -= k;
            let (spec, ready) = (c.spec, c.ready);
            c.fwd.push(&c.out[k..], |f| {
                if f.block >= ready {
                    let s = clock(f);
                    rxs.block_from(0, Stream::Blanked(spec), center, f, s.tick.max(0.0) as u64, Some(&s));
                }
            });
        }
        self.fed += data.len() as u64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::receivers::plan;
    use dsp::demod::{AgcSpeed, Mode};
    use std::f64::consts::TAU;

    const RATES: [f64; 5] = [768_000.0, 384_000.0, 130_207.75, 65_103.875, 775_190.3];
    /// A KiwiSDR's ADC (Hz): its slices come at this over 2R.
    const KIWI_ADC: f64 = 66_666_368.2;

    fn spec(freq_hz: f64, mode: Mode, rate: u32) -> ReceiverSpec {
        let (low_hz, high_hz) = mode.default_passband();
        ReceiverSpec {
            freq_hz,
            mode,
            low_hz,
            high_hz,
            cw_pitch_hz: 600.0,
            agc: AgcSpeed::Off,
            agc_tuning: Default::default(),
            eq_on: false,
            eq_graphic: false,
            eq: vec![],
            gain_db: 0.0,
            rate,
            nr: None,
            raw: false,
            squelch: None,
            squelch_hang_s: 0.5,
            nb: None,
            notches: vec![],
            anf: false,
            apf: None,
            sam_sideband: 0,
            binaural: false,
            ctcss_hz: 0.0,
            cw_decode: false,
            adaptive: None,
            diversity: None,
            othr: None,
        }
    }

    struct Lcg(u64);
    impl Lcg {
        fn u(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((self.0 >> 40) as f32 / (1u64 << 24) as f32) - 0.5
        }
        /// About Gaussian, unit variance per component.
        fn g(&mut self) -> f32 {
            (0..12).map(|_| self.u()).sum()
        }
    }

    /// A signal (absolute Hz, as a function of the time in s) at `fs` round `center`, for `secs`, through one
    /// receiver, pushed in uneven pieces: its frames.
    fn run(
        fs: f64,
        center: f64,
        s: ReceiverSpec,
        secs: f64,
        mut sig: impl FnMut(f64) -> Complex32,
        mut each: impl FnMut(&mut IqFeed, usize, &Arc<AudioSink>),
    ) -> Vec<AudioFrame> {
        let per = 512.0;
        let mut feed = IqFeed::new(fs, center, per);
        feed.set_level_db(0.0);
        let sink = AudioSink::new(Arc::new(tokio::sync::Notify::new()));
        feed.set_receiver(1, s, sink.clone());
        let total = (secs * fs) as usize;
        let mut at = 0usize;
        let mut frames = Vec::new();
        for (k, len) in [1000usize, 1234, 377, 4000, 2222].iter().cycle().enumerate() {
            if at >= total {
                break;
            }
            let n = (*len).min(total - at);
            let x: Vec<Complex32> = (at..at + n).map(|i| sig(i as f64 / fs)).collect();
            feed.push(5_000_000 + (at as f64 * per) as u64, &x);
            at += n;
            each(&mut feed, k, &sink);
            frames.extend(sink.frames.lock().drain(..));
        }
        frames
    }

    fn tone(center: f64, hz: f64, amp: f64) -> impl FnMut(f64) -> Complex32 {
        move |t| Complex32::from_polar(amp as f32, (TAU * ((hz - center) * t).fract()) as f32)
    }

    /// The audio's frequency over `x` (mono at `rate`): its zero crossings, interpolated, first to last.
    fn freq(x: &[f32], rate: f64) -> f64 {
        let mut cross = Vec::new();
        for i in 1..x.len() {
            if x[i - 1] < 0.0 && x[i] >= 0.0 {
                cross.push(i as f64 - 1.0 + (-x[i - 1] / (x[i] - x[i - 1])) as f64);
            }
        }
        (cross.len() - 1) as f64 / ((cross[cross.len() - 1] - cross[0]) / rate)
    }

    fn mono(frames: &[AudioFrame], from: usize) -> Vec<f32> {
        frames[from..].iter().flat_map(|f| f.samples.iter().copied()).collect()
    }

    /// The decimation and resampling chosen: the HL2's rate whole at every output rate; others the most decimation
    /// that leaves the rate; the block sizes about 20 ms of 2s, 3s and 5s, bins about 25 Hz.
    #[test]
    fn plans_and_block_sizes() {
        let (n, l) = block_sizes(768_000.0);
        assert_eq!((n, l), (30_720, 15_360));
        for (rate, d) in [(12_000, 64), (24_000, 32), (48_000, 16), (96_000, 8), (192_000, 4), (384_000, 2)] {
            assert_eq!(plan(768_000.0, n, l, rate, 768_000.0), crate::receivers::Plan { d, resample: false });
        }
        // (measured off its nominal rate: resampled, the decimation the same)
        assert_eq!(plan(768_000.0, n, l, 48_000, 768_000.1), crate::receivers::Plan { d: 16, resample: true });
        assert_eq!(block_sizes(96_000.0), (3_840, 1_920));
        for fs in RATES.into_iter().chain([KIWI_ADC / 1024.0, 12_000.0, 1_000_000.0]) {
            let (n, l) = block_sizes(fs);
            let ms = l as f64 / fs * 1e3;
            assert!((16.0..=25.0).contains(&ms) && n == 2 * l, "{fs}: {n}/{l}, {ms:.1} ms");
            assert!(fs / n as f64 <= 32.0, "{fs}: bins {:.1} Hz", fs / n as f64);
            for rate in [12_000u32, 24_000, 48_000, 96_000, 192_000, 384_000] {
                let p = plan(fs, n, l, rate, fs);
                assert!(n % p.d == 0 && l % p.d == 0);
                if (rate as f64) <= fs {
                    assert!(fs / p.d as f64 >= rate as f64, "{fs} {rate} {p:?}");
                    eprintln!("{fs}: {rate} from {:.1} (d {})", fs / p.d as f64, p.d);
                }
            }
        }
    }

    /// A tone at a known level and frequency, at every window rate, in USB, CW and AM: the signal reported at its
    /// level (0.1 dB) and the audio at its frequency (0.1 Hz).
    #[test]
    fn a_tone_comes_out_at_its_level_and_frequency() {
        let center = 7.1e6;
        let dial = 7.1123e6;
        for fs in RATES {
            for (mode, rate, hz, want) in [
                (Mode::Usb, 48_000, dial + 1_234.5, 1_234.5),
                (Mode::Usb, 12_000, dial + 777.7, 777.7),
                (Mode::Cwu, 12_000, dial, 600.0),
                (Mode::Cwl, 24_000, dial + 25.0, 575.0),
                (Mode::Lsb, 24_000, dial - 2_000.0, 2_000.0),
            ] {
                let frames = run(fs, center, spec(dial, mode, rate), 2.0, tone(center, hz, 0.01), |_, _, _| {});
                let last = frames.last().unwrap();
                assert_eq!(last.rate, rate);
                assert!(frames.iter().all(|f| f.samples.len() == rate as usize / 50), "{fs} {mode:?}: 20 ms frames");
                assert!((last.signal_db + 40.0).abs() < 0.1, "{fs} {mode:?}: signal {:.3} dB", last.signal_db);
                let got = freq(&mono(&frames, 20), rate as f64);
                eprintln!(
                    "{fs} {mode:?} {rate}: signal {:+.4} dB off, audio {:+.4} Hz off",
                    last.signal_db + 40.0,
                    got - want
                );
                assert!((got - want).abs() < 0.1, "{fs} {mode:?}: {got:.3} Hz, wanted {want}");
            }
            // AM: a carrier at −34 dBFS modulated 50 % at 1 kHz; the audio at 1 kHz.
            let am = move |t: f64| {
                Complex32::from_polar(
                    (0.02 * (1.0 + 0.5 * (TAU * 1000.0 * t).sin())) as f32,
                    (TAU * ((dial - center) * t).fract()) as f32,
                )
            };
            let frames = run(fs, center, spec(dial, Mode::Am, 12_000), 2.0, am, |_, _, _| {});
            let last = frames.last().unwrap();
            // (carrier and sidebands: 0.02² (1 + 0.5²/2))
            let want_db = 10.0 * (0.0004f64 * 1.125).log10();
            assert!((last.signal_db as f64 - want_db).abs() < 0.1, "{fs} AM: signal {:.3} dB", last.signal_db);
            let got = freq(&mono(&frames, 20), 12_000.0);
            eprintln!(
                "{fs} AM: signal {:+.4} dB off, audio {:+.4} Hz off",
                last.signal_db as f64 - want_db,
                got - 1000.0
            );
            assert!((got - 1000.0).abs() < 0.1, "{fs} AM: {got:.3} Hz");
        }
    }

    /// The level of a tone at `hz` in the audio (by its own frequency, over the last second).
    fn level_at(x: &[f32], rate: f64, hz: f64) -> f64 {
        let n = x.len();
        let (mut re, mut im) = (0.0, 0.0);
        for (i, &v) in x.iter().enumerate() {
            // (a Hann window: the other tones 20 Hz away don't leak in)
            let w = 0.5 - 0.5 * (TAU * i as f64 / n as f64).cos();
            let ph = TAU * hz * i as f64 / rate;
            re += v as f64 * w * ph.cos();
            im += v as f64 * w * ph.sin();
        }
        20.0 * ((re * re + im * im).sqrt() * 4.0 / n as f64).log10()
    }

    /// The passband's edges where they're set: −6 dB within 20 Hz of each, at every window rate.
    #[test]
    fn filter_edges_where_set() {
        let center = 14.1e6;
        let dial = 14.101e6;
        for fs in RATES {
            let mut s = spec(dial, Mode::Usb, 12_000);
            (s.low_hz, s.high_hz) = (300.0, 2_700.0);
            let probes: Vec<f64> =
                [1500.0, 240.0, 270.0, 300.0, 330.0, 360.0, 2640.0, 2670.0, 2700.0, 2730.0, 2760.0].to_vec();
            let p2 = probes.clone();
            let sig = move |t: f64| {
                p2.iter()
                    .map(|&a| Complex32::from_polar(0.003, (TAU * ((dial + a - center) * t).fract()) as f32))
                    .sum::<Complex32>()
            };
            let frames = run(fs, center, s, 3.0, sig, |_, _, _| {});
            let x = mono(&frames, frames.len() - 100);
            let lv: Vec<f64> = probes.iter().map(|&a| level_at(&x, 12_000.0, a)).collect();
            let rel: Vec<f64> = lv.iter().map(|v| v - lv[0]).collect();
            // where it crosses −6 dB, between the probes either side
            let cross = |idx: &[usize]| -> f64 {
                for w in idx.windows(2) {
                    let (a, b) = (rel[w[0]], rel[w[1]]);
                    if (a + 6.0) * (b + 6.0) <= 0.0 {
                        return probes[w[0]] + (probes[w[1]] - probes[w[0]]) * (-6.0 - a) / (b - a);
                    }
                }
                f64::NAN
            };
            let low = cross(&[1, 2, 3, 4, 5]);
            let high = cross(&[6, 7, 8, 9, 10]);
            eprintln!("{fs}: −6 dB at {low:.1} and {high:.1} Hz");
            assert!((low - 300.0).abs() < 20.0, "{fs}: low edge at {low:.1} ({rel:?})");
            assert!((high - 2700.0).abs() < 20.0, "{fs}: high edge at {high:.1} ({rel:?})");
        }
    }

    /// I/Q at 48 kHz from a KiwiSDR's 130207.75 kS/s slice: the tone where it is (offset, sign) at its level; and I/Q
    /// faster than the slice (192 kHz): at that rate, the tone still there.
    #[test]
    fn iq_from_a_slow_window() {
        let fs = 130_207.75;
        let (center, freq) = (10.0e6, 10.01e6);
        for (rate, off) in [(48_000u32, 7_000.0), (48_000, -15_500.0), (192_000, 31_000.0)] {
            let edge = 0.46 * rate as f64;
            let s = ReceiverSpec { low_hz: -edge, high_hz: edge, ..spec(freq, Mode::Iq, rate) };
            let frames = run(fs, center, s, 1.5, tone(center, freq + off, 0.01), |_, _, _| {});
            let last = frames.last().unwrap();
            assert_eq!((last.rate, last.channels, last.samples.len()), (rate, 2, 2 * rate as usize / 50));
            let z: Vec<Complex32> = frames[frames.len() - 20..]
                .iter()
                .flat_map(|f| f.samples.chunks_exact(2).map(|p| Complex32::new(p[0], p[1])))
                .collect();
            let level = 20.0 * (z.iter().map(|v| v.norm()).sum::<f32>() / z.len() as f32 / 0.01).log10();
            assert!(level.abs() < 0.1, "{rate} at {off}: {level:.3} dB");
            let turn: f64 = z.windows(2).map(|w| (w[1] * w[0].conj()).arg() as f64).sum::<f64>() / (z.len() - 1) as f64;
            let hz = turn * rate as f64 / TAU;
            eprintln!("I/Q {rate} from {fs}: tone at {off}: level {level:+.4} dB, {:+.4} Hz", hz - off);
            assert!((hz - off).abs() < 0.1, "{rate}: {hz:.3} Hz, wanted {off}");
        }
    }

    /// On noise alone, and a tone 20 dB over the noise in the passband: the SNR as it is, at every window rate.
    #[test]
    fn squelch_snr_on_noise() {
        let center = 3.6e6;
        let dial = 3.61e6;
        for fs in RATES {
            for (amp_db, want) in [(None, f32::NAN), (Some(20.0f64), 20.0f32)] {
                let mut s = spec(dial, Mode::Usb, 12_000);
                (s.low_hz, s.high_hz) = (300.0, 2_700.0);
                // noise: σ² per component, so 2σ² over fs; in the passband 2σ²·2400/fs
                let sigma = 1e-4f64;
                let pb = 2.0 * sigma * sigma * 2400.0 / fs;
                let amp = amp_db.map_or(0.0, |d| (pb * 10f64.powf(d / 10.0)).sqrt());
                let mut rng = Lcg(99);
                let sig = move |t: f64| {
                    Complex32::new(rng.g(), rng.g()) * sigma as f32
                        + Complex32::from_polar(amp as f32, (TAU * ((dial + 1500.0 - center) * t).fract()) as f32)
                };
                let frames = run(fs, center, s, 3.0, sig, |_, _, _| {});
                let snr: Vec<f32> = frames[frames.len() - 50..].iter().map(|f| f.snr_db).collect();
                let mean = snr.iter().sum::<f32>() / snr.len() as f32;
                eprintln!("{fs}: tone {amp_db:?} dB over: SNR {mean:.2} dB");
                if want.is_nan() {
                    assert!(mean < 3.0, "{fs}: noise alone read {mean:.2} dB");
                } else {
                    assert!((mean - want).abs() < 1.0, "{fs}: {mean:.2} dB, wanted {want}");
                }
            }
        }
    }

    /// A retune within the window is bridged: no break, the frames' ticks and stamps straight on, the audio moving to
    /// the new tone's note.
    #[test]
    fn a_retune_is_bridged() {
        let fs = 130_207.75;
        let center = 7.0e6;
        let dial = 7.01e6;
        let s = spec(dial, Mode::Usb, 12_000);
        let s2 = ReceiverSpec { freq_hz: dial + 500.0, ..s.clone() };
        let frames = run(fs, center, s, 2.0, tone(center, dial + 1500.0, 0.01), move |feed, k, sink| {
            if k == 60 {
                feed.set_receiver(1, s2.clone(), sink.clone());
            }
        });
        assert!(frames.iter().skip(1).all(|f| !f.discontinuity), "a break");
        for w in frames.windows(2) {
            assert_eq!(w[1].tick - w[0].tick, 240 * 6400, "ticks straight on");
        }
        let tail = mono(&frames, frames.len() - 25);
        let got = freq(&tail, 12_000.0);
        assert!((got - 1000.0).abs() < 0.2, "{got:.2} Hz after the retune");
    }

    /// The source's true rate changed as it runs (30 ppm, and then back): no click (no sample-to-sample step past the
    /// tone's own), the tone still where it was.
    #[test]
    fn a_rate_change_does_not_click() {
        let fs = 130_207.75;
        let center = 7.0e6;
        let dial = 7.01e6;
        let s = spec(dial, Mode::Usb, 48_000);
        let frames = run(fs, center, s, 2.0, tone(center, dial + 1000.0, 0.01), |feed, k, _| {
            if k == 40 {
                feed.set_true_rate(fs * (1.0 + 30e-6));
            }
            if k == 80 {
                feed.set_true_rate(fs);
            }
        });
        let x = mono(&frames, 10);
        let peak = x.iter().fold(0f32, |m, v| m.max(v.abs()));
        let step = x.windows(2).fold(0f32, |m, w| m.max((w[1] - w[0]).abs()));
        // (a 1 kHz sine at 48 kHz steps at most 2π/48 of its peak a sample)
        let most = peak * (TAU / 48.0) as f32 * 1.01;
        assert!(step <= most, "a step of {step} (a sine's most {most})");
        assert!(frames.iter().skip(1).all(|f| !f.discontinuity));
    }

    /// Frames' stamps exactly from the source's time base: 20 ms apart in its ticks, and a burst at a known tick
    /// heard there.
    #[test]
    fn utc_stamps_follow_the_time_base() {
        for fs in [130_207.75, 768_000.0, 65_103.875] {
            let center = 5.0e6;
            let dial = 5.001e6;
            let per = 512.0;
            // a source whose ticks are each a little longer than nominal (its clock slow by 12 ppm)
            let tb = TimeBase {
                tick: 5_000_000.0,
                utc_ns: 1_766_000_000_000_000_000,
                ns_per_tick: 1e9 / (fs * per) * (1.0 + 12e-6),
            };
            let burst_s = 1.3;
            let sigma = 2e-3;
            let sig = move |t: f64| {
                let a = (-0.5 * ((t - burst_s) / sigma).powi(2)).exp() * 0.02;
                Complex32::from_polar(a as f32, (TAU * ((dial + 1500.0 - center) * t).fract()) as f32)
            };
            let mut s = spec(dial, Mode::Usb, 48_000);
            s.agc = AgcSpeed::Off;
            let frames = run(fs, center, s, 2.0, sig, |feed, k, _| {
                if k == 0 {
                    feed.set_true_rate(fs / (1.0 + 12e-6));
                    feed.set_time(Some(tb));
                }
            });
            let stamped: Vec<&AudioFrame> = frames.iter().filter(|f| f.utc_ns.is_some()).collect();
            assert!(stamped.len() > 50);
            // 20 ms of the source's true time apart (0.24 µs of rounding)
            for w in stamped.windows(2) {
                let d = w[1].utc_ns.unwrap() as i64 - w[0].utc_ns.unwrap() as i64;
                assert!((d - 20_000_000).abs() <= 1_000, "{fs}: frames {d} ns apart");
            }
            // the burst: the energy's centroid by the stamps
            let (mut sum, mut wsum) = (0.0f64, 0.0f64);
            for f in &stamped {
                for (j, v) in f.samples.iter().enumerate() {
                    let t = f.utc_ns.unwrap() as f64 + j as f64 * 1e9 / 48_000.0 * (1.0);
                    let e = (*v as f64).powi(2);
                    sum += (t - tb.utc_ns as f64) * e;
                    wsum += e;
                }
            }
            let heard = sum / wsum;
            let want = tb.utc_ns(5_000_000.0 + burst_s * fs * per) - tb.utc_ns;
            let err_us = (heard - want as f64) / 1e3;
            let worst = stamped
                .windows(2)
                .map(|w| (w[1].utc_ns.unwrap() as i64 - w[0].utc_ns.unwrap() as i64 - 20_000_000).abs())
                .max()
                .unwrap();
            eprintln!("{fs}: the burst {err_us:+.2} µs from its time; frames 20 ms apart to {worst} ns");
            assert!(err_us.abs() < 5.0, "{fs}: the burst {err_us:+.2} µs from its time");
        }
    }

    /// What a receiver costs from a window at each rate, measured: run by hand (`cargo test --release -p engine
    /// feed::tests::bench -- --ignored --nocapture`). The front end alone, then with receivers; the difference a
    /// receiver's share.
    #[test]
    #[ignore]
    fn bench() {
        dsp::flush_denormals();
        let secs = 10.0;
        for fs in [768_000.0, 130_207.75, 65_103.875, 775_190.3] {
            let x: Vec<Complex32> = {
                let mut rng = Lcg(1);
                (0..fs as usize)
                    .map(|i| {
                        Complex32::new(rng.u(), rng.u()) * 1e-3
                            + Complex32::from_polar(0.01, (i as f32 * 0.011).fract() * std::f32::consts::TAU)
                    })
                    .collect()
            };
            let cost = |rxs: &[ReceiverSpec]| -> f64 {
                let mut feed = IqFeed::new(fs, 7.0e6, 512.0);
                let sinks: Vec<_> = rxs.iter().map(|_| AudioSink::new(Arc::new(tokio::sync::Notify::new()))).collect();
                for (i, (s, k)) in rxs.iter().zip(&sinks).enumerate() {
                    feed.set_receiver(i as u32 + 1, s.clone(), k.clone());
                }
                let t0 = std::time::Instant::now();
                let mut tick = 0u64;
                for _ in 0..secs as usize {
                    for c in x.chunks(1024) {
                        feed.push(tick, c);
                        tick += c.len() as u64 * 512;
                    }
                    for k in &sinks {
                        k.frames.lock().clear();
                    }
                }
                t0.elapsed().as_secs_f64() / secs * 100.0
            };
            let base = cost(&[]);
            for (name, s) in [
                ("USB 12k", ReceiverSpec { agc: AgcSpeed::Medium, ..spec(7.01e6, Mode::Usb, 12_000) }),
                ("USB 48k", ReceiverSpec { agc: AgcSpeed::Medium, ..spec(7.01e6, Mode::Usb, 48_000) }),
                ("I/Q 48k", spec(7.01e6, Mode::Iq, 48_000)),
            ] {
                let eight = cost(&vec![s; 8]);
                println!(
                    "{fs:>10.2} S/s: front end {base:.2} % of a core; {name}: {:.3} % a receiver",
                    (eight - base) / 8.0
                );
            }
        }
    }

    /// A noise blanker on a feed: impulses taken out at a rate other than the HL2's.
    #[test]
    fn the_blanker_runs_on_a_feed() {
        let fs = 130_207.75;
        let center = 7.0e6;
        let dial = 7.01e6;
        let base = spec(dial, Mode::Usb, 12_000);
        let impulsive = || {
            let mut rng = Lcg(5);
            let mut n = 0usize;
            move |t: f64| {
                n += 1;
                let mut z = Complex32::new(rng.g(), rng.g()) * 1e-4
                    + Complex32::from_polar(0.001, (TAU * ((dial + 1000.0 - center) * t).fract()) as f32);
                if n % 1302 < 2 {
                    z += Complex32::new(0.5, 0.3);
                }
                z
            }
        };
        let plain = run(fs, center, base.clone(), 2.0, impulsive(), |_, _, _| {});
        let nb = ReceiverSpec {
            nb: Some(NbSpec { kind: dsp::nb::Kind::Nb, fill: dsp::nb::Fill::Zero, level: 50.0 }),
            ..base
        };
        let blanked = run(fs, center, nb, 2.0, impulsive(), |_, _, _| {});
        let p = |f: &[AudioFrame]| {
            let x = mono(f, f.len() - 40);
            10.0 * (x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64).log10()
        };
        let (a, b) = (p(&plain), p(&blanked));
        eprintln!("impulses: {a:.1} dB without the blanker, {b:.1} dB with");
        assert!(b < a - 6.0, "the blanker took out {:.1} dB", a - b);
    }
}
