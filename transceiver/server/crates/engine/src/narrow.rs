//! Zoomed spectra finer than a DDC's own (`SpectrumSource::DdcNarrow`): a view zoomed well inside its DDC takes a
//! channel from the DDC's I/Q (the receivers' fast-convolution front end: shifted to the view, filtered, decimated)
//! and runs its own 8,192-point FFT on that, so the narrower the view the finer the bins: 192 kHz (23.4 Hz bins) for
//! a view up to 150 kHz wide, down to 24 kHz (2.9 Hz) for one up to 18.75 kHz. The DDC's own spectrum has 46.9 Hz
//! bins whatever the zoom. Frames overlap by 3/4, so even the finest gives ~12 a second.

use crate::windows::{DDC_RATE, RX_L, RX_N};
use dsp::fastconv::{Channel, Forward, Passband};
use dsp::snapshot::Averager;
use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;

pub const N: usize = 8192;
const HOP: usize = N / 4;
/// The decimations from the DDC's 768 kHz, coarsest first: 192, 96, 48 and 24 kHz.
pub const DECIMATIONS: [usize; 4] = [4, 8, 16, 32];
/// A view goes to a level when its span is at most this share of the level's rate, and leaves it past `OUT`.
const IN: f64 = 0.78;
const OUT: f64 = 0.85;
/// The channel's passband, each side of its centre, as a share of its rate; a view kept inside ±`KEEP` of the
/// channel's centre doesn't move it.
const PASS: f64 = 0.46;
const KEEP: f64 = 0.44;

const _: () = {
    let mut i = 0;
    while i < DECIMATIONS.len() {
        assert!(RX_N % DECIMATIONS[i] == 0 && RX_L % DECIMATIONS[i] == 0);
        i += 1;
    }
};

/// The decimation for a view `span_hz` wide (its current one `now`, for the hysteresis), or None: the DDC's own
/// spectrum is fine enough.
pub fn decimation_for(span_hz: f64, now: Option<usize>) -> Option<usize> {
    // The finest level the span fits (entering one); the current one kept while the span still fits it (leaving).
    let fits = |d: usize, share: f64| span_hz <= share * DDC_RATE / d as f64;
    let finest = DECIMATIONS.iter().rev().copied().find(|&d| fits(d, IN));
    match now {
        Some(c) if fits(c, OUT) => Some(finest.map_or(c, |f| f.max(c))),
        _ => finest,
    }
}

pub struct Narrow {
    /// The DDC it reads.
    pub window: u8,
    pub d: usize,
    /// The channel's centre (absolute Hz) and the DDC's centre it was set against.
    pub center: f64,
    ddc_center: f64,
    chan: Option<Channel>,
    ring: Vec<Complex32>,
    block: Vec<Complex32>,
    fft: Arc<dyn Fft<f32>>,
    buf: Vec<Complex32>,
    scratch: Vec<Complex32>,
    win: Vec<f32>,
    norm: f32,
    power: Vec<f32>,
    pub avg: Averager,
    peak: bool,
    pub out: Vec<f32>,
    pub last_tick: u64,
}

impl Narrow {
    pub fn new(window: u8, d: usize, center: f64, peak: bool) -> Narrow {
        let fft = FftPlanner::new().plan_fft_forward(N);
        let win = dsp::window::blackman_harris(N);
        let sum: f64 = win.iter().map(|&x| x as f64).sum();
        Narrow {
            window,
            d,
            center,
            ddc_center: f64::NAN,
            chan: None,
            ring: Vec::with_capacity(2 * N),
            block: Vec::new(),
            scratch: vec![Complex32::new(0.0, 0.0); fft.get_inplace_scratch_len()],
            fft,
            buf: vec![Complex32::new(0.0, 0.0); N],
            win,
            norm: (1.0 / (sum * sum)) as f32,
            power: vec![0.0; N],
            avg: Averager::new(N, peak),
            peak,
            out: vec![0.0; N],
            last_tick: 0,
        }
    }

    pub fn rate(&self) -> f64 {
        DDC_RATE / self.d as f64
    }

    pub fn bin_hz(&self) -> f64 {
        self.rate() / N as f64
    }

    /// Bin 0's frequency (absolute Hz): the bins run from the channel's centre − rate/2.
    pub fn first_hz(&self) -> f64 {
        self.center - self.rate() / 2.0
    }

    /// Whether a view from `lo` to `hi` stays inside this channel (else it's made again around the view).
    pub fn holds(&self, lo: f64, hi: f64) -> bool {
        let k = KEEP * self.rate();
        lo >= self.center - k && hi <= self.center + k
    }

    /// Start over: what's in hand no longer belongs (the DDC moved, or samples went missing).
    pub fn restart(&mut self) {
        self.chan = None;
        self.ring.clear();
        self.avg = Averager::new(N, self.peak);
    }

    pub fn set_peak(&mut self, peak: bool) {
        self.peak = peak;
        self.avg.set_peak(peak);
    }

    /// One block of the DDC's front end (centred `ddc_center`): the channel's samples, and a frame every HOP.
    pub fn block(&mut self, fwd: &Forward, ddc_center: f64, tick: u64) {
        if ddc_center != self.ddc_center {
            if self.ddc_center.is_finite() {
                self.restart();
            }
            self.ddc_center = ddc_center;
        }
        let offset = self.center - ddc_center;
        let pass = Passband { low: -PASS * self.rate(), high: PASS * self.rate() };
        let chan = self.chan.get_or_insert_with(|| Channel::new(fwd, self.d, offset, pass));
        chan.process(fwd, &mut self.block);
        self.ring.extend_from_slice(&self.block);
        while self.ring.len() >= N {
            for ((b, &x), &k) in self.buf.iter_mut().zip(&self.ring[..N]).zip(&self.win) {
                *b = x * k;
            }
            self.fft.process_with_scratch(&mut self.buf, &mut self.scratch);
            // fftshift: power[0] is −rate/2.
            let h = N / 2;
            for j in 0..N {
                self.power[j] = self.buf[(j + h) % N].norm_sqr() * self.norm;
            }
            self.avg.add(&self.power);
            self.last_tick = tick;
            self.ring.drain(..HOP);
        }
    }
}

/// A front end of the DDC's own for its narrow views (the receivers' may not be running): the same blocks.
#[cfg(test)]
pub fn front_end() -> Forward {
    Forward::new(DDC_RATE, RX_N, RX_L)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_narrower_the_view_the_finer_the_level() {
        assert_eq!(decimation_for(560e3, None), None);
        assert_eq!(decimation_for(140e3, None), Some(4));
        assert_eq!(decimation_for(60e3, None), Some(8));
        assert_eq!(decimation_for(30e3, None), Some(16));
        assert_eq!(decimation_for(5e3, None), Some(32));
        // (hysteresis: a little wider than a level takes keeps it)
        assert_eq!(decimation_for(19.5e3, Some(32)), Some(32));
        assert_eq!(decimation_for(21e3, Some(32)), Some(16));
        assert_eq!(decimation_for(155e3, Some(4)), Some(4));
        assert_eq!(decimation_for(170e3, Some(4)), None);
        // (narrower again: straight to the finer level)
        assert_eq!(decimation_for(10e3, Some(8)), Some(32));
    }

    #[test]
    fn a_tone_lands_in_its_bin_at_its_level() {
        // A DDC at 14.000 MHz, a tone at +12,345.6 Hz; a 24 kHz channel centred at 14.010 MHz.
        let tone = 12_345.6;
        let mut fwd = front_end();
        let mut n = Narrow::new(0, 32, 14.010e6, false);
        let samples: Vec<Complex32> = (0..(DDC_RATE as usize))
            .map(|i| Complex32::from_polar(0.5, (std::f64::consts::TAU * tone * i as f64 / DDC_RATE) as f32))
            .collect();
        fwd.push(&samples, |f| n.block(f, 14.0e6, 0));
        assert!(n.avg.frames() > 0);
        let frames = n.avg.take(&mut n.out);
        assert!(frames > 5);
        let (k, &p) = n.out.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
        let hz = n.first_hz() + k as f64 * n.bin_hz();
        assert!((hz - (14.0e6 + tone)).abs() < n.bin_hz(), "peak at {hz}");
        // the level as the DDC's spectrum reads it: amplitude 0.5 → power 0.25 (within the window's scalloping)
        let db = 10.0 * (p as f64).log10();
        assert!((db - 10.0 * 0.25f64.log10()).abs() < 1.0, "{db} dB");
    }
}
