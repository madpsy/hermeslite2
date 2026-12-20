//! The OTH radar canceller on a receiver (`dsp::othr`, in its IQ mode).
//!
//! A radar is 10–30 kHz wide and the canceller does best seeing all of it, ahead of any filter or AGC: so a receiver
//! with it on takes a slice of its source's stream (96 kHz, or its I/Q rate if wider) round itself, refers it to the
//! antenna, and runs the canceller on that. The cleaned slice then goes through a front end of its own, and from
//! there the receiver's chain is the one it always has (channel, notches, demodulator, AGC, the rest), the slice in
//! place of the window. Every source a receiver can be on comes through here the same way: an HL2's window, a
//! KiwiSDR's slice, a USB SDR's stream, a remote receiver.
//!
//! The canceller delays what it passes by a fixed amount (about 0.6 s; 0.3 s at Fast), radar or none, so locking and
//! letting go never glitch. The receiver's audio is that much later, its timestamps still those of the samples
//! (the slice's own clock is carried through). Its start is a gap that long; nothing heard before is heard twice.
//!
//! The slice stays put while the receiver tunes within it, so tuning is as quick as ever (it is the delayed signal
//! that is tuned); a passband that goes within a quarter of the slice's rate of its edge moves it, which starts the
//! canceller's trackers again, as a retune does in the reference (the signal already in its delay line keeps its
//! radar's comb, and a radar back at the same rate is taken back at once).

use super::{Ctx, LNA_REF_DB, Receiver, compensate, deliver_block, plan, process};
use crate::feed::SrcClock;
use dsp::fastconv::{Channel, Forward, Passband};
use dsp::othr::{Othr, Quality};
use num_complex::Complex32;
use std::collections::VecDeque;

/// The slice the canceller sees, at least: room for a 30 kHz radar off to one side of the receiver.
pub const SLICE_RATE: f64 = 96_000.0;
/// How far the passband may go from the slice's centre before the slice moves, as a share of its rate.
const KEEP: f64 = 0.25;
/// The slice's passband, as a share of its rate either side (inside it the channel is flat).
const SLICE_PB: f64 = 0.46;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OthrSpec {
    pub quality: Quality,
}

/// One radar being taken out, for the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OthrRadar {
    /// Sweeps a second.
    pub rate_hz: f32,
    /// Where it is (absolute Hz) and how wide, 6 dB down (Hz; 0: it fills the slice).
    pub centre_hz: f64,
    pub width_hz: f32,
    /// How radar-like, 0..1, and how long it has been locked (s).
    pub score: f32,
    pub locked_s: f32,
}

/// The canceller's state on a receiver, for the page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OthrStatus {
    /// Running on this receiver's signal (on, and the receiver's audio made by this server).
    pub on: bool,
    /// The delay it adds (s).
    pub delay_s: f32,
    /// The slice it sees (Hz).
    pub slice_hz: f32,
    pub radars: Vec<OthrRadar>,
    /// Total power taken out of the slice, dB (smoothed over about a second).
    pub removed_db: f32,
}

/// Where the slice's samples came from: from slice sample `idx` on, `per` source ticks apart from `tick`, centred at
/// `centre`; and the source's clock (None: an HL2's ADC).
#[derive(Clone, Copy)]
struct Mark {
    idx: u64,
    tick: f64,
    per: f64,
    centre: f64,
    src: Option<SrcClock>,
}

pub(crate) struct OthrStage {
    quality: Quality,
    /// The stream it was made for: (rate, FFT, block) and the rate it was asked for.
    made_for: (u64, usize, usize, u64),
    d: usize,
    centre: f64,
    chan: Channel,
    lna_comp: f32,
    othr: Othr,
    slice: Vec<Complex32>,
    bi: Vec<f32>,
    bq: Vec<f32>,
    oi: Vec<f32>,
    oq: Vec<f32>,
    cleaned: Vec<Complex32>,
    /// Cleaned samples still to drop: the canceller's first output, from before its input began.
    skip: usize,
    /// Slice samples in so far.
    n_in: u64,
    fwd: Forward,
    marks: VecDeque<Mark>,
}

/// The slice's rate wanted for a receiver: `SLICE_RATE`, or its I/Q rate if that is wider.
fn target(r: &Receiver) -> f64 {
    let rate = if r.spec.mode == dsp::demod::Mode::Iq { r.spec.rate as f64 } else { 0.0 };
    SLICE_RATE.max(rate)
}

impl OthrStage {
    fn new(f: &Forward, want: f64, quality: Quality, centre: f64) -> OthrStage {
        // (the most decimation that leaves at least the rate wanted; the whole stream if it's narrower)
        let d = plan(f.fs, f.n, f.l, want as u32, f.fs).d;
        let fs = f.fs / d as f64;
        let pb = Passband { low: -SLICE_PB * fs, high: SLICE_PB * fs };
        let chan = Channel::new(f, d, 0.0, pb);
        let othr = Othr::iq(fs as f32, quality);
        let (n, l) = super::block_sizes(fs);
        OthrStage {
            quality,
            made_for: (f.fs.to_bits(), f.n, f.l, want.to_bits()),
            d,
            centre,
            chan,
            lna_comp: f32::NAN,
            skip: othr.latency(),
            othr,
            slice: Vec::new(),
            bi: Vec::new(),
            bq: Vec::new(),
            oi: Vec::new(),
            oq: Vec::new(),
            cleaned: Vec::new(),
            n_in: 0,
            fwd: Forward::new(fs, n, l),
            marks: VecDeque::new(),
        }
    }

    fn fits(&self, f: &Forward, want: f64, quality: Quality) -> bool {
        self.made_for == (f.fs.to_bits(), f.n, f.l, want.to_bits()) && self.quality == quality
    }

    /// The slice's rate.
    pub(crate) fn rate(&self) -> f64 {
        self.fwd.fs
    }

    fn status(&self) -> OthrStatus {
        let (pin, pout) = self.othr.powers();
        OthrStatus {
            on: true,
            delay_s: (self.othr.latency() as f64 / self.rate()) as f32,
            slice_hz: self.rate() as f32,
            radars: self
                .othr
                .radars()
                .iter()
                .map(|x| OthrRadar {
                    rate_hz: x.rate_hz,
                    centre_hz: self.centre + x.centre_hz as f64,
                    width_hz: x.width_hz,
                    score: x.score,
                    locked_s: x.locked_s,
                })
                .collect(),
            removed_db: if pin > 0.0 && pout > 0.0 { 10.0 * (pin / pout).log10() } else { 0.0 },
        }
    }
}

/// The mark that dates slice sample `c` (the last one at or before it; the first for one before any).
fn mark_for(marks: &VecDeque<Mark>, c: i64) -> Mark {
    *marks.iter().rev().find(|m| m.idx as i64 <= c).or(marks.front()).expect("a mark")
}

/// Where the receiver's passband is centred (absolute Hz), and half its width.
fn passband_centre(r: &Receiver) -> (f64, f64) {
    let (lo, hi) = super::spec_range(&r.spec);
    ((lo + hi) / 2.0, (hi - lo) / 2.0)
}

/// One block of the receiver's stream (`f`, centred at `center`, its first output sample at `tick` or the source's
/// clock `src`) through the canceller and on through the receiver's chain: what `block_from` does without it.
pub(crate) fn block(r: &mut Receiver, f: &Forward, center: f64, tick: u64, ctx: &Ctx) {
    let src = ctx.src;
    let quality = r.spec.othr.map_or(Quality::Best, |o| o.quality);
    let want = target(r);
    let (pc, half) = passband_centre(r);
    let mut st = match r.othr.take() {
        Some(s) if s.fits(f, want, quality) => s,
        _ => {
            // (a new stream for the chain: its channel, resampler and noise start again)
            fresh_chain(r);
            Box::new(OthrStage::new(f, want, quality, pc))
        }
    };
    // The slice moves only when the passband nears its edge.
    let keep = (KEEP * st.rate() - half).max(0.0);
    if (pc - st.centre).abs() > keep {
        st.centre = pc;
        st.othr.reset();
    }
    let fs_true = src.map_or(f.fs, |s| s.fs);
    let mut off = st.centre - center;
    if fs_true != f.fs {
        off *= f.fs / fs_true;
    }
    st.chan.set_offset(off);
    st.chan.process(f, &mut st.slice);
    // Referred to the antenna here, as the samples come (the canceller delays them; the LNA may move meanwhile).
    compensate(&mut st.lna_comp, &mut st.slice, 10f32.powf((LNA_REF_DB - ctx.lna) / 20.0));
    let d = st.d as f64;
    let mark = match src {
        Some(s) => Mark { idx: st.n_in, tick: s.tick, per: s.per_sample * d, centre: st.centre, src: Some(s) },
        None => {
            Mark { idx: st.n_in, tick: tick as f64, per: hl2::proto::ADC_HZ / f.fs * d, centre: st.centre, src: None }
        }
    };
    // (a stream's first block is dated from its first sample, its filter's delay not taken off as later blocks'
    // is: the slice's first samples dated from the second block's mark instead)
    if st.marks.len() == 1 && st.marks[0].idx == 0 {
        let m0 = &mut st.marks[0];
        m0.tick = mark.tick - mark.idx as f64 * mark.per;
    }
    st.marks.push_back(mark);
    st.n_in += st.slice.len() as u64;

    let n = st.slice.len();
    st.bi.clear();
    st.bq.clear();
    st.bi.extend(st.slice.iter().map(|z| z.re));
    st.bq.extend(st.slice.iter().map(|z| z.im));
    st.oi.resize(n, 0.0);
    st.oq.resize(n, 0.0);
    st.othr.process_iq(&st.bi, &st.bq, &mut st.oi, &mut st.oq);
    let k = st.skip.min(n);
    st.skip -= k;
    st.cleaned.clear();
    st.cleaned.extend(st.oi[k..].iter().zip(&st.oq[k..]).map(|(&i, &q)| Complex32::new(i, q)));

    let status = st.status();
    let OthrStage { fwd, marks, cleaned, d, .. } = &mut *st;
    let d = *d;
    let (n2, l2) = (fwd.n, fwd.l);
    let base = r.spec.freq_hz + r.spec.mode.channel_offset(r.spec.cw_pitch_hz);
    fwd.push(cleaned, |f2| {
        // (output sample 0 of a block is input sample block·l, less the filter's delay, the first block's from the
        // stream's first sample as a window's is; the cleaned stream's sample c is the slice's sample c)
        let c = ((f2.block * l2 as u64) as i64 - ((n2 - l2) / 2) as i64).max(0);
        let m = mark_for(marks, c);
        let t = m.tick + (c - m.idx as i64) as f64 * m.per;
        let src2 = m.src.map(|s| SrcClock { tick: t, per_sample: m.per, fs: s.fs / d as f64, ..s });
        let fs_true2 = src2.map_or(f2.fs, |s| s.fs);
        let mut off2 = base - m.centre;
        if fs_true2 != f2.fs {
            off2 *= f2.fs / fs_true2;
        }
        let p = plan(f2.fs, f2.n, f2.l, r.spec.rate, fs_true2);
        let ctx2 = Ctx { src: src2, ..*ctx };
        if let Some(frame) = process(r, f2, m.centre, off2, t.max(0.0) as u64, p, &ctx2, true) {
            deliver_block(r, frame, src2.as_ref());
        }
    });
    // (marks no block can need again: before the next block's first sample)
    let need = (fwd.block * l2 as u64) as i64 - ((n2 - l2) / 2) as i64;
    while marks.len() >= 2 && marks[1].idx as i64 <= need {
        marks.pop_front();
    }
    *r.sink.othr.lock() = status;
    r.othr = Some(st);
}

/// The receiver's chain starting again on another stream (the canceller turned on or off, or its slice made anew).
pub(crate) fn fresh_chain(r: &mut Receiver) {
    r.channel = None;
    r.resampler = None;
    r.lna_comp = f32::NAN;
    r.n0 = f32::NAN;
    r.tuned = f64::NAN;
    r.discontinuity = true;
    r.framer = None;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feed::IqFeed;
    use crate::receivers::{AudioFrame, AudioSink, ReceiverSpec, Receivers, Stream};
    use dsp::demod::{AgcSpeed, Mode};
    use std::f64::consts::TAU;
    use std::sync::Arc;

    const CENTER: f64 = 14.2e6;
    const FS: f64 = 768_000.0;
    const DIAL: f64 = 14.205e6;

    fn spec(othr: Option<Quality>) -> ReceiverSpec {
        let (low_hz, high_hz) = Mode::Usb.default_passband();
        ReceiverSpec {
            freq_hz: DIAL,
            mode: Mode::Usb,
            low_hz,
            high_hz,
            cw_pitch_hz: 600.0,
            agc: AgcSpeed::Off,
            agc_tuning: Default::default(),
            eq_on: false,
            eq_graphic: false,
            eq: vec![],
            gain_db: 0.0,
            rate: 12_000,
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
            othr: othr.map(|quality| OthrSpec { quality }),
        }
    }

    /// An FMCW radar: `rate` sweeps a second from `f0` across `span` Hz (absolute), starting again exactly.
    fn radar(t: f64, rate: f64, f0: f64, span: f64) -> (f64, f64) {
        let p = 1.0 / rate;
        let u = (t % p) / p;
        let cycles = (f0 - CENTER) * t + 0.5 * span * u * u * p;
        let ph = TAU * cycles.fract();
        (ph.cos(), ph.sin())
    }

    /// The station's tone in the audio (Hz): not a multiple of the radar's 40 Hz (a carrier on one repeats with the
    /// radar, and is taken for it: the reference's limit too).
    const TONE: f64 = 1_013.0;

    /// The window's samples: a 40 Hz radar 14 kHz wide across the receiver (`radar_amp`), the station (a tone in USB,
    /// from `tone_from` s), and the noise floor.
    fn scene(radar_amp: f64, tone_from: f64) -> impl FnMut(usize) -> Complex32 {
        let mut seed = 3u64;
        let mut u = move || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 40) as f32 / (1u64 << 24) as f32) - 0.5
        };
        move |i| {
            let t = i as f64 / FS;
            let (ri, rq) = radar(t, 40.0, CENTER + 1_000.0, 14_000.0);
            let mut z =
                Complex32::new((radar_amp * ri) as f32, (radar_amp * rq) as f32) + Complex32::new(u(), u()) * 3.5e-4;
            if t >= tone_from {
                z += Complex32::from_polar(0.0015, (TAU * ((DIAL + TONE - CENTER) * t).fract()) as f32);
            }
            z
        }
    }

    /// `secs` of the scene through a receiver on an HL2 window (its ticks as the window gives them); `each` after
    /// every block of the window (its index).
    fn run_hl2(
        s: ReceiverSpec,
        secs: f64,
        mut sig: impl FnMut(usize) -> Complex32,
        mut each: impl FnMut(&mut Receivers, u64),
    ) -> (Vec<AudioFrame>, Arc<AudioSink>) {
        let (n, l) = (crate::windows::RX_N, crate::windows::RX_L);
        let sink = AudioSink::new(Arc::new(tokio::sync::Notify::new()));
        let mut rxs = Receivers::default();
        rxs.set(1, s, sink.clone());
        rxs.set_window(1, Some(0));
        let mut fwd = Forward::new(FS, n, l);
        let tick0 = 1_000_000u64;
        let mut frames = Vec::new();
        let total = (secs * FS) as usize;
        let mut at = 0;
        while at < total {
            let x: Vec<Complex32> = (at..at + l).map(&mut sig).collect();
            fwd.push(&x, |f| {
                let tick = tick0 + 100 * (f.block * l as u64).saturating_sub(((n - l) / 2) as u64);
                rxs.block(0, Stream::Raw(&[]), CENTER, f, tick);
            });
            at += l;
            each(&mut rxs, (at / l) as u64);
            frames.extend(sink.frames.lock().drain(..));
        }
        (frames, sink)
    }

    /// The station's tone against everything else in the audio, dB, over the frames from `from` s of audio on.
    fn tone_snr(frames: &[AudioFrame], from: f64) -> f64 {
        let rate = frames[0].rate as f64;
        let x: Vec<f32> = frames.iter().flat_map(|f| f.samples.iter().copied()).skip((from * rate) as usize).collect();
        let (mut c, mut s) = (0f64, 0f64);
        for (i, &v) in x.iter().enumerate() {
            let ph = TAU * TONE * i as f64 / rate;
            c += v as f64 * ph.cos();
            s += v as f64 * ph.sin();
        }
        let n = x.len() as f64;
        let tone = 2.0 * (c * c + s * s) / (n * n);
        let total = x.iter().map(|&v| v as f64 * v as f64).sum::<f64>() / n;
        10.0 * (tone / (total - tone)).log10()
    }

    #[test]
    fn a_radar_is_taken_out_of_a_receivers_audio() {
        let (off, _) = run_hl2(spec(None), 7.0, scene(0.01, 0.0), |_, _| {});
        let (on, sink) = run_hl2(spec(Some(Quality::Best)), 7.0, scene(0.01, 0.0), |_, _| {});
        // (the audio with the canceller is 0.6 s behind: the last 2 s of each, near enough the same signal)
        let (before, after) = (tone_snr(&off, 4.5), tone_snr(&on, 4.0));
        assert!(before < -3.0 && after > before + 12.0, "{before:.1} dB → {after:.1} dB");
        let st = sink.othr.lock().clone();
        assert!(st.on && (st.delay_s - 0.614).abs() < 0.01 && st.slice_hz == 96_000.0, "{st:?}");
        assert_eq!(st.radars.len(), 1, "{st:?}");
        let r = st.radars[0];
        assert!((r.rate_hz - 40.0).abs() < 0.01, "{r:?}");
        // (its width as the reference measures it: 6 dB down on a spectrum smoothed over 1 kHz, which reads wide on a
        // synthetic sweep this far over the noise)
        assert!(
            (r.centre_hz - (CENTER + 8_000.0)).abs() < 1_500.0 && r.width_hz > 12_000.0 && r.width_hz < 26_000.0,
            "{r:?}"
        );
        assert!(st.removed_db > 5.0, "{st:?}");
        // One pass: still most of it, half the delay.
        let (fast, sink) = run_hl2(spec(Some(Quality::Fast)), 7.0, scene(0.01, 0.0), |_, _| {});
        let st = sink.othr.lock().clone();
        assert!(st.delay_s < 0.35 && tone_snr(&fast, 4.0) > before + 10.0, "{st:?}");
    }

    #[test]
    fn its_audio_is_dated_as_the_signal_was_received() {
        // No radar; the station from 2.5 s. With the canceller the audio comes 0.6 s later, but each frame's tick is
        // the time its samples were at the antenna: the tone starts at the same tick either way, and the frames run
        // on 20 ms apart, the first after the gap.
        let onset = |frames: &[AudioFrame]| -> f64 {
            let rate = frames[0].rate as f64;
            let per = hl2::proto::ADC_HZ / rate;
            for f in frames {
                if let Some(i) = f.samples.iter().position(|v| v.abs() > 0.0075) {
                    return (f.tick as f64 + i as f64 * per) / hl2::proto::ADC_HZ;
                }
            }
            panic!("no tone");
        };
        let (off, _) = run_hl2(spec(None), 4.0, scene(0.0, 2.5), |_, _| {});
        let (on, _) = run_hl2(spec(Some(Quality::Best)), 4.0, scene(0.0, 2.5), |_, _| {});
        let level = on.iter().rev().take(10).flat_map(|f| f.samples.iter()).fold(0f32, |m, v| m.max(v.abs()));
        assert!(level > 0.012, "{level}");
        let (a, b) = (onset(&off), onset(&on));
        assert!((a - b).abs() < 0.001, "the tone at {a:.4} s without, {b:.4} s with");
        // (after the first, which like a window's first block is dated from the stream's first sample)
        let per_frame = (hl2::proto::ADC_HZ * 0.02) as u64;
        assert!(on[1..].windows(2).all(|w| w[1].tick == w[0].tick + per_frame));
        assert!(on[0].discontinuity && on[1..].iter().all(|f| !f.discontinuity));
        // (the first frame dated where the receiver began, after the channel's own delay; the gap at the start is
        // the canceller's delay)
        assert!(off.len() - on.len() >= 28 && off.len() - on.len() <= 33, "{} {}", off.len(), on.len());
    }

    #[test]
    fn the_slice_moves_only_when_the_passband_nears_its_edge() {
        let centre = |rxs: &Receivers| rxs.map[&1].othr.as_ref().map(|s| s.centre);
        let mut seen = Vec::new();
        let start = spec(Some(Quality::Best));
        run_hl2(start.clone(), 1.6, scene(0.0, 0.0), |rxs, b| {
            seen.push((b, centre(rxs)));
            let mut s = start.clone();
            // 10 kHz up at 0.4 s: inside the slice; 40 kHz up at 0.8 s: the slice moves there.
            s.freq_hz = DIAL
                + if b >= 40 {
                    40_000.0
                } else if b >= 20 {
                    10_000.0
                } else {
                    0.0
                };
            rxs.set(1, s, rxs.map[&1].sink.clone());
        });
        let pc = DIAL + 1_500.0; // (USB's 100..2900 Hz passband's middle)
        let at = |b: u64| seen.iter().find(|x| x.0 == b).unwrap().1.unwrap();
        assert!((at(10) - pc).abs() < 1.0);
        assert!((at(30) - pc).abs() < 1.0, "{}", at(30));
        assert!((at(60) - (pc + 40_000.0)).abs() < 1.0, "{}", at(60));
    }

    #[test]
    fn off_the_chain_is_back_on_the_window_at_once() {
        let mut s = spec(Some(Quality::Best));
        let (frames, sink) = run_hl2(s.clone(), 2.0, scene(0.0, 0.0), |rxs, b| {
            if b == 50 {
                s.othr = None;
                rxs.set(1, s.clone(), rxs.map[&1].sink.clone());
            }
        });
        assert!(!sink.othr.lock().on);
        // (the canceller's frames, then a break, then the window's again: 20 ms apart, the times jumping on by the
        // delay)
        let k = frames.iter().rposition(|f| f.discontinuity).unwrap();
        assert!(k > 0 && frames[k].tick > frames[k - 1].tick + (0.5 * hl2::proto::ADC_HZ) as u64);
        assert!(frames[k + 1..].windows(2).all(|w| w[1].tick == w[0].tick + (0.02 * hl2::proto::ADC_HZ) as u64));
    }

    #[test]
    fn a_receiver_on_another_source_runs_it_on_that_sources_clock() {
        // A source at 130 kHz (a KiwiSDR's slice: its rate, and its own ticks): the slice is the whole stream.
        let fs = 130_207.75;
        let per = 512.0;
        let mut feed = IqFeed::new(fs, CENTER, per);
        feed.set_level_db(0.0);
        let sink = AudioSink::new(Arc::new(tokio::sync::Notify::new()));
        feed.set_receiver(1, spec(Some(Quality::Best)), sink.clone());
        let mut sig = scene(0.01, 0.0);
        let (mut at, total) = (0usize, (6.0 * fs) as usize);
        let mut frames = Vec::new();
        while at < total {
            let k = 3000.min(total - at);
            // (the scene's samples at this source's rate)
            let x: Vec<Complex32> = (at..at + k).map(|i| sig(((i as f64) * FS / fs) as usize)).collect();
            feed.push(5_000_000 + (at as f64 * per) as u64, &x);
            at += k;
            frames.extend(sink.frames.lock().drain(..));
        }
        let st = sink.othr.lock().clone();
        assert!(st.on && st.slice_hz == fs as f32 && st.radars.len() == 1, "{st:?}");
        assert!((st.radars[0].rate_hz - 40.0).abs() < 0.05, "{st:?}");
        assert!(tone_snr(&frames, 3.5) > 5.0, "{}", tone_snr(&frames, 3.5));
        let step = frames[1].tick - frames[0].tick;
        assert!(frames[1..].windows(2).all(|w| w[1].tick - w[0].tick == step));
    }
}
