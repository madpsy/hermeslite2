//! The network's weights: the NRW1 format `tools/convert_weights.py` writes.

pub(crate) struct Lstm {
    /// [4·hidden × input], gate order input, forget, cell, output.
    pub w_ih: Vec<f32>,
    /// [4·hidden × hidden]
    pub w_hh: Vec<f32>,
    /// bias_ih + bias_hh
    pub b: Vec<f32>,
    pub input: usize,
    /// [4·hidden × (input + hidden)]: each row its w_ih row then its w_hh row (one pass over [x | h] for a step whose
    /// input is all there at once: the time LSTM's).
    pub w_cat: Vec<f32>,
}

pub(crate) struct Linear {
    /// [rows × cols], row major
    pub w: Vec<f32>,
    pub b: Vec<f32>,
    pub cols: usize,
}

pub(crate) struct Norm {
    pub w: Vec<f32>,
    pub b: Vec<f32>,
}

pub(crate) struct Block {
    pub time_norm: Norm,
    pub time_lstm: Lstm,
    pub time_proj: Linear,
    pub band_norm: Norm,
    pub band_fwd: Lstm,
    pub band_rev: Lstm,
    pub band_proj: Linear,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MaskMode {
    Tanh,
    Clip(f32),
}

/// One model, immutable once loaded (shared by every stream that uses it).
pub struct Model {
    pub sample_rate: u32,
    pub n_fft: usize,
    pub hop: usize,
    pub bins: usize,
    pub hidden: usize,
    pub mask: MaskMode,
    pub(crate) eps: f32,
    pub(crate) widths: Vec<usize>,
    pub(crate) enc: Vec<(Linear, Norm)>,
    pub(crate) blocks: Vec<Block>,
    pub(crate) dec: Vec<(Norm, Linear)>,
    /// Hann window and DFT tables [bins × n_fft].
    pub(crate) window: Vec<f32>,
    pub(crate) cos: Vec<f32>,
    pub(crate) sin: Vec<f32>,
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn u32(&mut self) -> Result<u32, String> {
        let s = self.b.get(self.at..self.at + 4).ok_or("truncated")?;
        self.at += 4;
        Ok(u32::from_le_bytes(s.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_bits(self.u32()?))
    }
    fn vec(&mut self, n: usize) -> Result<Vec<f32>, String> {
        let s = self.b.get(self.at..self.at + 4 * n).ok_or("truncated")?;
        self.at += 4 * n;
        Ok(s.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect())
    }
    fn norm(&mut self, h: usize) -> Result<Norm, String> {
        Ok(Norm { w: self.vec(h)?, b: self.vec(h)? })
    }
    fn linear(&mut self, rows: usize, cols: usize) -> Result<Linear, String> {
        Ok(Linear { w: self.vec(rows * cols)?, b: self.vec(rows)?, cols })
    }
    fn lstm(&mut self, input: usize, hidden: usize) -> Result<Lstm, String> {
        let w_ih = self.vec(4 * hidden * input)?;
        let w_hh = self.vec(4 * hidden * hidden)?;
        let b_ih = self.vec(4 * hidden)?;
        let b_hh = self.vec(4 * hidden)?;
        let b = b_ih.iter().zip(&b_hh).map(|(a, b)| a + b).collect();
        let w_cat = (0..4 * hidden)
            .flat_map(|r| w_ih[r * input..(r + 1) * input].iter().chain(&w_hh[r * hidden..(r + 1) * hidden]).copied())
            .collect();
        Ok(Lstm { w_ih, w_hh, b, input, w_cat })
    }
}

impl Model {
    pub fn load(bytes: &[u8]) -> Result<Model, String> {
        if bytes.get(..4) != Some(b"NRW1".as_slice()) {
            return Err("not an NRW1 model".into());
        }
        let mut r = Reader { b: bytes, at: 4 };
        if r.u32()? != 1 {
            return Err("unknown NRW version".into());
        }
        let sample_rate = r.u32()?;
        let n_fft = r.u32()? as usize;
        let hop = r.u32()? as usize;
        let bins = r.u32()? as usize;
        let hidden = r.u32()? as usize;
        let nblocks = r.u32()? as usize;
        let bands = r.u32()? as usize;
        let clip = r.u32()? != 0;
        let max_mask = r.f32()?;
        let eps = r.f32()?;
        let widths: Vec<usize> = (0..bands).map(|_| r.u32().map(|v| v as usize)).collect::<Result<_, _>>()?;
        if widths.iter().sum::<usize>() != bins || bins != n_fft / 2 + 1 || hidden % 2 != 0 {
            return Err("inconsistent model dimensions".into());
        }
        let h = hidden;
        let mut enc = Vec::with_capacity(bands);
        for &w in &widths {
            let lin = r.linear(h, 2 * w)?;
            enc.push((lin, r.norm(h)?));
        }
        let mut blocks = Vec::with_capacity(nblocks);
        for _ in 0..nblocks {
            let time_norm = r.norm(h)?;
            let time_lstm = r.lstm(h, h)?;
            let time_proj = r.linear(h, h)?;
            let band_norm = r.norm(h)?;
            let band_fwd = r.lstm(h, h / 2)?;
            let band_rev = r.lstm(h, h / 2)?;
            let band_proj = r.linear(h, h)?;
            blocks.push(Block { time_norm, time_lstm, time_proj, band_norm, band_fwd, band_rev, band_proj });
        }
        let mut dec = Vec::with_capacity(bands);
        for &w in &widths {
            let n = r.norm(h)?;
            dec.push((n, r.linear(4 * w, h)?));
        }
        if r.at != bytes.len() {
            return Err(format!("{} bytes left over", bytes.len() - r.at));
        }
        let pi = std::f32::consts::PI;
        let window = (0..n_fft).map(|n| 0.5 - 0.5 * (2.0 * pi * n as f32 / n_fft as f32).cos()).collect();
        let mut cos = vec![0.0; bins * n_fft];
        let mut sin = vec![0.0; bins * n_fft];
        for k in 0..bins {
            for n in 0..n_fft {
                // The angle reduced mod n_fft first: exact for large k·n.
                let a = 2.0 * std::f64::consts::PI * ((k * n) % n_fft) as f64 / n_fft as f64;
                cos[k * n_fft + n] = a.cos() as f32;
                sin[k * n_fft + n] = a.sin() as f32;
            }
        }
        Ok(Model {
            sample_rate,
            n_fft,
            hop,
            bins,
            hidden,
            mask: if clip { MaskMode::Clip(max_mask) } else { MaskMode::Tanh },
            eps,
            widths,
            enc,
            blocks,
            dec,
            window,
            cos,
            sin,
        })
    }

    pub fn bands(&self) -> usize {
        self.widths.len()
    }
}
