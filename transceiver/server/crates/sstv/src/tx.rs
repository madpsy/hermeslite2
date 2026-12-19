//! The encoder (SSTV Next's tx.c): a picture to its waveform. Phase-continuous FM; segment boundaries come from the
//! absolute time since the start, so rounding never builds up over the picture.

use crate::image::Image;
use crate::modes::{Ch, F_SYNC, Mode, SegType};
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug)]
pub struct TxOpts {
    /// The output rate.
    pub fs: f64,
    /// A transmitter's sound card clock error (tests: slant).
    pub clock_ppm: f64,
    /// Mistuning, Hz (tests).
    pub freq_offset: f64,
    /// White noise, its SNR in 3 kHz (tests); ≤ -100: none.
    pub snr_db: f64,
    /// Silence before the header, and after the picture.
    pub lead_ms: f64,
    pub tail_ms: f64,
    pub seed: u32,
    /// The waveform's peak.
    pub amp: f64,
    /// Every tone `f` sent as `mirror_hz - f` (0: as it is): for a lower-sideband transmission made on the upper (3400
    /// keeps the tones within 1100–2300 Hz).
    pub mirror_hz: f64,
}

impl Default for TxOpts {
    fn default() -> Self {
        TxOpts {
            fs: 11025.0,
            clock_ppm: 0.0,
            freq_offset: 0.0,
            snr_db: -1000.0,
            lead_ms: 500.0,
            tail_ms: 500.0,
            seed: 12345,
            amp: 0.5,
            mirror_hz: 0.0,
        }
    }
}

struct Txs {
    fs: f64,
    k: f64,
    foff: f64,
    amp: f64,
    mirror: f64,
    ph: f64,
    /// The transmitter's time, s.
    t: f64,
    buf: Vec<f32>,
}

impl Txs {
    fn push(&mut self, f: f64) {
        if f <= 0.0 {
            self.buf.push(0.0);
            return;
        }
        let f = if self.mirror > 0.0 { self.mirror - f } else { f };
        self.buf.push((self.amp * self.ph.sin()) as f32);
        self.ph += 2.0 * PI * (f * self.k + self.foff) / self.fs;
        if self.ph > 2.0 * PI {
            self.ph -= 2.0 * PI;
        }
    }

    /// The sample (the receiver's time) where transmitter time `t` falls.
    fn sample_at(&self, t: f64) -> usize {
        (t * self.fs / self.k).round() as usize
    }

    fn tone(&mut self, f: f64, ms: f64) {
        let t1 = self.t + ms / 1000.0;
        let end = self.sample_at(t1);
        while self.buf.len() < end {
            self.push(f);
        }
        self.t = t1;
    }

    /// One scan; `vals` holds every pixel's 0..255.
    fn scan(&mut self, vals: &[u8], ms: f64, fb: f64, fw: f64) {
        let w = vals.len();
        let (t0, t1, pd) = (self.t, self.t + ms / 1000.0, (ms / 1000.0) / w as f64);
        let end = self.sample_at(t1);
        while self.buf.len() < end {
            let tt = self.buf.len() as f64 * self.k / self.fs - t0;
            let mut p = (tt / pd) as i64;
            if p < 0 {
                p = 0;
            }
            if p >= w as i64 {
                p = w as i64 - 1;
            }
            self.push(fb + (fw - fb) * vals[p as usize] as f64 / 255.0);
        }
        self.t = t1;
    }

    fn vis_header(&mut self, code: i32) {
        self.tone(1900.0, 300.0);
        self.tone(1200.0, 10.0);
        self.tone(1900.0, 300.0);
        self.tone(1200.0, 30.0);
        let mut ones = 0;
        for i in 0..7 {
            // (least significant first: 1 = 1100 Hz, 0 = 1300 Hz)
            let b = (code >> i) & 1;
            ones += b;
            self.tone(if b != 0 { 1100.0 } else { 1300.0 }, 30.0);
        }
        // (even parity; Robot 12 B/W goes out as 0x86, as MMSSTV and QSSTV send it)
        self.tone(if (ones & 1) != 0 || code == 6 { 1100.0 } else { 1300.0 }, 30.0);
        self.tone(1200.0, 30.0);
    }

    /// One six-bit FSK character (22 ms a bit, least significant first, 1900 Hz = 1, 2100 Hz = 0).
    fn fsk_char(&mut self, c: i32) {
        for i in 0..6 {
            self.tone(if (c >> i) & 1 != 0 { 1900.0 } else { 2100.0 }, 22.0);
        }
    }

    /// MMSSTV's narrow-mode header: 1900 Hz leader, 2100 Hz gap, 1900 Hz start bit, then 0x2D, 0x15, the mode byte,
    /// the mode byte ^ 0x15.
    fn narrow_vis_header(&mut self, code: i32) {
        self.tone(1900.0, 300.0);
        self.tone(2100.0, 100.0);
        self.tone(1900.0, 22.0);
        self.fsk_char(0x2D);
        self.fsk_char(0x15);
        self.fsk_char(code & 0x3F);
        self.fsk_char((code ^ 0x15) & 0x3F);
    }
}

/// The pixel values of one scan of transmitted line `line`.
fn seg_values(m: &Mode, img: &Image, line: usize, ch: Ch, row: usize, out: &mut [u8]) {
    let w = img.w;
    for (x, o) in out.iter_mut().enumerate() {
        if ch <= Ch::B {
            *o = img.px[((line * m.rows + row) * w + x) * 3 + ch as usize];
            continue;
        }
        let mut acc = 0.0;
        let mut cnt = 0;
        for r in 0..m.rows {
            if ch == Ch::Y && r != row {
                continue; // (luma: its own row)
            }
            let i = ((line * m.rows + r) * w + x) * 3;
            let (y, cr, cb) = m.rgb_to_ycc([img.px[i], img.px[i + 1], img.px[i + 2]]);
            acc += match ch {
                Ch::Y => y,
                Ch::Cr => cr,
                _ => cb,
            };
            cnt += 1;
        }
        // (chroma: the rows' average)
        let v = acc / cnt as f64;
        *o = if v < 0.0 {
            0
        } else if v > 255.0 {
            255
        } else {
            (v + 0.5) as u8
        };
    }
}

/// The test noise's normal deviates (a 32-bit LCG, Box–Muller), as SSTV Next's.
fn gauss(s: &mut u32) -> f64 {
    loop {
        *s = s.wrapping_mul(1103515245).wrapping_add(12345);
        let u1 = ((*s >> 8) as f64 + 0.5) / 16777216.0;
        *s = s.wrapping_mul(1103515245).wrapping_add(12345);
        let u2 = ((*s >> 8) as f64 + 0.5) / 16777216.0;
        if u1 > 0.0 {
            return (-2.0 * u1.ln()).sqrt() * (2.0 * PI * u2).cos();
        }
    }
}

/// The picture's waveform: header, lines, silence either side (the picture is resized to the mode's size).
pub fn encode(m: &Mode, src: &Image, o: &TxOpts) -> Vec<f32> {
    encode_with_phase(m, src, o).0
}

/// As [`encode`], and the oscillator's phase after it (radians), for what follows to carry on from (the FSK ID: no
/// click at the join).
pub fn encode_with_phase(m: &Mode, src: &Image, o: &TxOpts) -> (Vec<f32>, f64) {
    let img = src.resize(m.width, m.height);
    let mut t = Txs {
        fs: o.fs,
        k: 1.0 + o.clock_ppm * 1e-6,
        foff: o.freq_offset,
        amp: o.amp,
        mirror: o.mirror_hz,
        ph: 0.0,
        t: 0.0,
        buf: Vec::new(),
    };
    t.tone(0.0, o.lead_ms);
    if m.is_narrow() {
        t.narrow_vis_header(m.vis & 0xFF);
    } else {
        t.vis_header(m.vis);
    }
    if m.pre_sync_ms > 0.0 {
        t.tone(F_SYNC, m.pre_sync_ms);
    }
    let mut vals = vec![0u8; img.w];
    for line in 0..m.nlines() {
        for g in m.seg {
            if g.kind == SegType::Scan {
                seg_values(m, &img, line, g.ch, g.row, &mut vals);
                t.scan(&vals, g.ms, m.f_black(), m.f_white());
            } else {
                t.tone(g.freq, g.ms);
            }
        }
    }
    t.tone(0.0, o.tail_ms);
    if o.snr_db > -100.0 {
        add_noise(&mut t.buf, t.amp, o.snr_db, o.fs, o.seed);
    }
    (t.buf, t.ph)
}

/// White noise for a signal of peak `amp`, its SNR in 3 kHz (tests).
pub fn add_noise(x: &mut [f32], amp: f64, snr_db: f64, fs: f64, seed: u32) {
    // (SNR in 3 kHz: sigma² = Ps / (3000 · snr) · fs/2)
    let ps = amp * amp / 2.0;
    let sigma = (ps / (3000.0 * 10f64.powf(snr_db / 10.0)) * fs / 2.0).sqrt();
    let mut seed = seed;
    for v in x.iter_mut() {
        *v += (sigma * gauss(&mut seed)) as f32;
    }
}
