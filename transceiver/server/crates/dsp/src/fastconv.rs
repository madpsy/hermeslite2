//! Channel filters by fast convolution (overlap-save), after ka9q-radio: one forward FFT per input block serves every
//! channel taken from that stream; each channel multiplies the bins it needs by its filter's response and returns
//! to the time domain with a small inverse FFT at its own output rate. Decimation, the frequency shift and the
//! filtering cost one FFT per block for the stream plus one small FFT per channel.
//!
//! Input: complex samples at `fs`. Blocks of `l` new samples; FFT size `n` = `l` + `m` − 1, so the filters' impulse
//! responses may be `m` samples long at the input rate. Bins are `fs`/`n` apart. A channel with output rate
//! `fs`/`d` uses an inverse FFT of `n`/`d` points and keeps the last `l`/`d` of them.

use rustfft::num_complex::{Complex32 as C, Complex64};
use rustfft::{Fft, FftPlanner};
use std::f64::consts::TAU;
use std::sync::Arc;

pub struct Forward {
    pub n: usize,
    pub l: usize,
    pub fs: f64,
    fft: Arc<dyn Fft<f32>>,
    /// The last `n` − `l` input samples, then the block being collected.
    buf: Vec<C>,
    fill: usize,
    scratch: Vec<C>,
    /// The latest block's spectrum.
    pub spectrum: Vec<C>,
    /// Blocks completed (the phase reference for channels).
    pub block: u64,
}

impl Forward {
    pub fn new(fs: f64, n: usize, l: usize) -> Forward {
        assert!(l < n);
        let fft = FftPlanner::new().plan_fft_forward(n);
        Forward {
            n,
            l,
            fs,
            scratch: vec![C::new(0.0, 0.0); fft.get_inplace_scratch_len()],
            fft,
            buf: vec![C::new(0.0, 0.0); n],
            fill: n - l,
            spectrum: vec![C::new(0.0, 0.0); n],
            block: 0,
        }
    }

    pub fn bin_hz(&self) -> f64 {
        self.fs / self.n as f64
    }

    /// Restart (a retune): the overlap is cleared.
    pub fn reset(&mut self) {
        self.buf.iter_mut().for_each(|x| *x = C::new(0.0, 0.0));
        self.fill = self.n - self.l;
    }

    /// Add input; for every completed block, `on_block` is called with the spectrum ready.
    pub fn push(&mut self, mut data: &[C], mut on_block: impl FnMut(&Forward)) {
        while !data.is_empty() {
            let k = (self.n - self.fill).min(data.len());
            self.buf[self.fill..self.fill + k].copy_from_slice(&data[..k]);
            self.fill += k;
            data = &data[k..];
            if self.fill == self.n {
                self.spectrum.copy_from_slice(&self.buf);
                self.fft.process_with_scratch(&mut self.spectrum, &mut self.scratch);
                on_block(self);
                self.block += 1;
                let keep = self.n - self.l;
                self.buf.copy_within(self.l.., 0);
                self.fill = keep;
            }
        }
    }
}

/// The passband, relative to the channel's frequency, in Hz (low < high; either may be negative).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Passband {
    pub low: f64,
    pub high: f64,
}

pub struct Channel {
    /// Output rate decimation: `fs`/`d`.
    pub d: usize,
    nout: usize,
    lout: usize,
    ifft: Arc<dyn Fft<f32>>,
    scratch: Vec<C>,
    work: Vec<C>,
    /// Filter response at the output's bins (natural order), scaled for the round trip.
    hc: Vec<C>,
    /// Integer bin shift and the residual (Hz) left to the fine mixer.
    shift: i64,
    residual: f64,
    offset_hz: f64,
    passband: Passband,
    /// Fine mixer phase (cycles) and the forward block's index for the block-phase correction.
    nco: f64,
    fs_in: f64,
    n_in: usize,
    l_in: usize,
    kaiser_beta: f64,
}

/// I0, the modified Bessel function of the first kind (for the Kaiser window).
fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let q = x * x / 4.0;
    for k in 1..50 {
        term *= q / (k * k) as f64;
        sum += term;
        if term < 1e-12 * sum {
            break;
        }
    }
    sum
}

impl Channel {
    /// A channel from `fwd`'s stream at `fs`/`d`, centred `offset_hz` from the stream's centre.
    pub fn new(fwd: &Forward, d: usize, offset_hz: f64, passband: Passband) -> Channel {
        assert!(fwd.n.is_multiple_of(d) && fwd.l.is_multiple_of(d), "decimation must divide the block sizes");
        let nout = fwd.n / d;
        let ifft = FftPlanner::new().plan_fft_inverse(nout);
        let mut c = Channel {
            d,
            nout,
            lout: fwd.l / d,
            scratch: vec![C::new(0.0, 0.0); ifft.get_inplace_scratch_len()],
            ifft,
            work: vec![C::new(0.0, 0.0); nout],
            hc: vec![C::new(0.0, 0.0); nout],
            shift: 0,
            residual: 0.0,
            offset_hz: f64::NAN,
            passband,
            nco: 0.0,
            fs_in: fwd.fs,
            n_in: fwd.n,
            l_in: fwd.l,
            kaiser_beta: 7.0,
        };
        c.set_offset(offset_hz);
        c.design();
        c
    }

    pub fn rate(&self) -> f64 {
        self.fs_in / self.d as f64
    }

    /// Output samples per block.
    pub fn block_len(&self) -> usize {
        self.lout
    }

    pub fn passband(&self) -> Passband {
        self.passband
    }

    pub fn set_offset(&mut self, hz: f64) {
        if hz == self.offset_hz {
            return;
        }
        let bin = self.fs_in / self.n_in as f64;
        let shift = (hz / bin).round() as i64;
        let residual = hz - shift as f64 * bin;
        let redesign = residual != self.residual;
        self.offset_hz = hz;
        self.shift = shift;
        self.residual = residual;
        if redesign {
            self.design();
        }
    }

    pub fn set_passband(&mut self, p: Passband) {
        if p != self.passband {
            self.passband = p;
            self.design();
        }
    }

    /// The filter: a Kaiser-windowed complex band-pass of `m` = (n − l)/d + 1 taps at the output rate, its passband
    /// moved by the residual so that after the fine mixer it sits exactly where asked.
    fn design(&mut self) {
        let fs = self.rate();
        let m = (self.n_in - self.l_in) / self.d + 1;
        let lo = (self.passband.low + self.residual) / fs;
        let hi = (self.passband.high + self.residual) / fs;
        let mid = (m - 1) as f64 / 2.0;
        let i0b = bessel_i0(self.kaiser_beta);
        for x in self.hc.iter_mut() {
            *x = C::new(0.0, 0.0);
        }
        for (k, x) in self.hc.iter_mut().enumerate().take(m) {
            let t = k as f64 - mid;
            // Ideal complex band-pass: ∫ e^{j2πft} df over [lo, hi].
            let ideal = if t.abs() < 1e-9 {
                Complex64::new(hi - lo, 0.0)
            } else {
                let a = TAU * hi * t;
                let b = TAU * lo * t;
                Complex64::new(a.sin() - b.sin(), b.cos() - a.cos()) / (TAU * t)
            };
            let r = 2.0 * k as f64 / (m - 1) as f64 - 1.0;
            let w = bessel_i0(self.kaiser_beta * (1.0 - r * r).max(0.0).sqrt()) / i0b;
            *x = C::new((ideal.re * w) as f32, (ideal.im * w) as f32);
        }
        FftPlanner::new().plan_fft_forward(self.nout).process(&mut self.hc);
        // Forward FFT of n points and inverse of nout: the round trip scales by n.
        let scale = 1.0 / self.n_in as f32;
        for x in self.hc.iter_mut() {
            *x *= scale;
        }
    }

    /// The channel's next `block_len()` output samples, from `fwd`'s current block.
    pub fn process(&mut self, fwd: &Forward, out: &mut Vec<C>) {
        let n = self.n_in as i64;
        let nout = self.nout;
        let half = nout / 2;
        for j in 0..nout {
            let jj = if j < half { j as i64 } else { j as i64 - nout as i64 };
            let k = (self.shift + jj).rem_euclid(n) as usize;
            self.work[j] = fwd.spectrum[k] * self.hc[j];
        }
        self.ifft.process_with_scratch(&mut self.work, &mut self.scratch);
        // Shifting by `shift` bins mixes each block from its own start; the stream is continuous if each block is
        // rotated by the phase its start has: e^{-j2π·shift·block·l/n}.
        let cyc =
            ((self.shift as i128 * fwd.block as i128 * self.l_in as i128).rem_euclid(n as i128)) as f64 / n as f64;
        let rot = C::from_polar(1.0, (-TAU * cyc) as f32);
        // Then the fine mixer, continuous across blocks.
        let step = -self.residual / self.rate();
        let skip = nout - self.lout;
        out.clear();
        for (i, &y) in self.work[skip..].iter().enumerate() {
            let ph = self.nco + step * i as f64;
            let lo = C::from_polar(1.0, (TAU * ph.fract()) as f32);
            out.push(y * rot * lo);
        }
        self.nco = (self.nco + step * self.lout as f64).rem_euclid(1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(fs: f64, f: f64, n: usize, start: usize) -> Vec<C> {
        (start..start + n).map(|i| C::from_polar(1.0, (TAU * f * i as f64 / fs) as f32)).collect()
    }

    /// The receivers' configuration (50 % overlap, 20 ms impulse): an SSB filter's skirt is steep: a tone 250 Hz
    /// outside the passband is 60 dB down or more.
    #[test]
    fn steep_skirts() {
        let fs = 768e3;
        for (f, min_db) in [(3250.0, 60.0), (-150.0, 60.0), (1500.0, -0.1)] {
            let mut fwd = Forward::new(fs, 30_720, 15_360);
            let mut ch = Channel::new(&fwd, 16, 0.0, Passband { low: 100.0, high: 3000.0 });
            let mut got = Vec::new();
            let mut blk = Vec::new();
            fwd.push(&tone(fs, f, 15_360 * 6, 0), |b| {
                ch.process(b, &mut blk);
                got.extend_from_slice(&blk);
            });
            let p = got[1920..].iter().map(|z| z.norm_sqr()).sum::<f32>() / (got.len() - 1920) as f32;
            let db = 10.0 * p.log10();
            assert!(db <= -min_db, "{f} Hz: {db:.1} dB");
            // (and the passband's tone is there, at its level: a filter passing nothing would pass the rest)
            if min_db < 0.0 {
                assert!(db > -0.5, "{f} Hz: {db:.1} dB in the passband");
            }
        }
    }

    /// A tone inside the passband comes out at (tone − channel offset), at full amplitude, with continuous phase;
    /// a tone outside it is removed.
    #[test]
    fn shift_decimate_filter() {
        let fs = 768e3;
        let mut fwd = Forward::new(fs, 19_200, 15_360);
        // Offset not on the 40 Hz grid, so the fine mixer and block phase both matter.
        let off = 123_456.0;
        let mut ch = Channel::new(&fwd, 16, off, Passband { low: 200.0, high: 2800.0 });
        let mut got = Vec::new();
        let mut blk = Vec::new();
        let input: Vec<C> = tone(fs, off + 1000.0, 15_360 * 12, 0)
            .iter()
            .zip(tone(fs, off - 1000.0, 15_360 * 12, 0))
            .map(|(a, b)| a + b)
            .collect();
        fwd.push(&input, |f| {
            ch.process(f, &mut blk);
            got.extend_from_slice(&blk);
        });
        assert_eq!(got.len(), 960 * 12);
        // Skip the first two blocks (the filter filling); then the output is e^{j2π·1000·t}.
        let fo = 48e3;
        let mut err = 0f32;
        let ref0 = got[1920] / C::from_polar(1.0, (TAU * 1000.0 * 1920.0 / fo) as f32);
        for (i, &y) in got.iter().enumerate().skip(1920) {
            let want = ref0 * C::from_polar(1.0, (TAU * 1000.0 * i as f64 / fo) as f32);
            err = err.max((y - want).norm());
        }
        assert!((ref0.norm() - 1.0).abs() < 0.01, "gain {}", ref0.norm());
        assert!(err < 0.01, "error {err}");
    }
}
