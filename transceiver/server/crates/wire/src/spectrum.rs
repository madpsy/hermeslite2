//! Spectrum lines (`0x10`, server → client): one byte per pixel, full frames or threshold deltas
//! (plans/transceiver-wire.md section 4; the delta method follows the receiver project's version-2 spectrum coding).
//!
//! The encoder keeps what the client holds; a delta sends only the pixels that moved by at least the threshold,
//! so the client's picture is never more than the threshold away from the truth. State is committed only once the
//! frame has been accepted for sending.

pub const TYPE: u8 = 0x10;
pub const HLEN: usize = 28;
pub const HLEN_GEOM: usize = 44;

pub const FLAG_FULL: u8 = 1 << 0;
pub const FLAG_GEOM: u8 = 1 << 1;
pub const FLAG_MASK_SPARSE: u8 = 1 << 2;
pub const FLAG_VALUES_RESID: u8 = 1 << 3;
pub const FLAG_SHIFT: u8 = 1 << 4;
pub const FLAG_TX_OVERLAP: u8 = 1 << 5;
pub const FLAG_CLIPPED: u8 = 1 << 6;
pub const FLAG_GAIN_CHANGED: u8 = 1 << 7;

/// A line as the DSP side produces it, shared by every client that has the same view.
#[derive(Clone, Debug)]
pub struct Line {
    pub source: u8,
    /// Centre frequency of pixel 0, and the pixel spacing.
    pub first_px_hz: f64,
    pub hz_per_px: f64,
    pub frames: u32,
    pub tick: u64,
    pub window: Option<u8>,
    pub windows_stitched: u8,
    pub lna_db: i8,
    pub rx_filter: u8,
    /// FLAG_TX_OVERLAP | FLAG_CLIPPED | FLAG_GAIN_CHANGED as they apply.
    pub flags: u8,
    /// dB per pixel.
    pub db: Vec<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scale {
    pub ref_cdb: i16,
    pub step_cdb: u8,
}

impl Scale {
    /// From the line's values: top = the maximum, bottom = the lower of the minimum and (1st percentile − 10 dB),
    /// 6 dB of margin each side, a step of 0.25–2.55 dB spreading the span over 255 codes.
    pub fn choose(db: &[f32]) -> Scale {
        let finite = || db.iter().cloned().filter(|v| v.is_finite());
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        for v in finite() {
            lo = lo.min(v);
            hi = hi.max(v);
        }
        if !lo.is_finite() {
            return Scale { ref_cdb: -15000, step_cdb: 50 };
        }
        // 1st percentile from a 256-bin histogram over [lo, hi].
        let span = (hi - lo).max(1e-3);
        let mut hist = [0u32; 256];
        let mut n = 0u32;
        for v in finite() {
            hist[(((v - lo) / span) * 255.0) as usize] += 1;
            n += 1;
        }
        let want = (n as f32 * 0.01).ceil() as u32;
        let mut acc = 0;
        let mut p1 = lo;
        for (i, &h) in hist.iter().enumerate() {
            acc += h;
            if acc >= want {
                p1 = lo + span * i as f32 / 255.0;
                break;
            }
        }
        let lo = lo.max(p1 - 10.0) - 6.0;
        let hi = hi + 6.0;
        let ref_cdb = (lo as f64 * 100.0).floor().clamp(i16::MIN as f64, i16::MAX as f64) as i16;
        let step = (((hi - lo) as f64 * 100.0) / 255.0).ceil().clamp(25.0, 255.0) as u8;
        Scale { ref_cdb, step_cdb: step }
    }

    /// The code for a dB value: rounded, clamped (never wrapped); NaN → 0. Also says whether the value was above the
    /// top of the scale by more than `tol_cdb` (a misfit that forces a new full frame).
    #[inline]
    pub fn code(&self, db: f32, tol_cdb: f32) -> (u8, bool) {
        if db.is_nan() {
            return (0, false);
        }
        let c = (db * 100.0 - self.ref_cdb as f32) / self.step_cdb as f32;
        let top = 255.0 + tol_cdb / self.step_cdb as f32;
        let misfit = db.is_finite() && c > top;
        (c.round().clamp(0.0, 255.0) as u8, misfit)
    }

    pub fn db(&self, code: u8) -> f32 {
        (self.ref_cdb as f32 + code as f32 * self.step_cdb as f32) / 100.0
    }
}

/// Per (client, view) encoder state.
#[derive(Default)]
pub struct Encoder {
    held: Option<Vec<u8>>,
    scale: Option<Scale>,
    geom: (f64, f64),
    seq: u16,
    since_full_ms: u32,
    force_full: bool,
    // Scratch
    codes: Vec<u8>,
    idx: Vec<u32>,
    vals: Vec<u8>,
    res: Vec<i16>,
}

/// An encoded frame not yet committed.
pub struct Pending {
    pub bytes: Vec<u8>,
    pub full: bool,
    codes: Vec<u8>,
    scale: Scale,
    geom: (f64, f64),
}

fn leb_len(mut v: u32) -> usize {
    let mut n = 1;
    while v >= 0x80 {
        v >>= 7;
        n += 1;
    }
    n
}

fn put_leb(out: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        out.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

impl Encoder {
    pub fn new() -> Encoder {
        Encoder::default()
    }

    /// The next frame must be full (keyframe request, threshold change, a write that failed).
    pub fn force_full(&mut self) {
        self.force_full = true;
    }

    /// Encode a line for this client. `thr_cdb`: the delta threshold; `keyframe_ms`: the longest time between full
    /// frames; `interval_ms`: the time this line represents.
    pub fn encode(&mut self, view_id: u16, line: &Line, thr_cdb: u32, keyframe_ms: u32) -> Pending {
        let n = line.db.len();
        let geom = (line.first_px_hz, line.hz_per_px);
        let mut full = self.force_full
            || self.held.as_ref().is_none_or(|h| h.len() != n)
            || self.since_full_ms >= keyframe_ms
            || geom != self.geom;
        let mut scale = self.scale.unwrap_or(Scale { ref_cdb: 0, step_cdb: 50 });
        self.codes.clear();
        if !full {
            let mut misfit = false;
            for &v in &line.db {
                let (c, m) = scale.code(v, thr_cdb as f32);
                misfit |= m;
                self.codes.push(c);
            }
            full = misfit;
        }
        if full {
            scale = Scale::choose(&line.db);
            return self.emit_full(view_id, line, scale, geom);
        }
        let held = self.held.as_ref().unwrap();
        let min_diff = (thr_cdb / scale.step_cdb as u32 + 1).min(255) as i16;
        self.idx.clear();
        self.vals.clear();
        self.res.clear();
        let (mut sparse, mut esc, mut last) = (2usize, 0usize, -1i64);
        for i in 0..n {
            let d = self.codes[i] as i16 - held[i] as i16;
            if d.abs() >= min_diff {
                self.idx.push(i as u32);
                self.vals.push(self.codes[i]);
                self.res.push(d);
                sparse += leb_len((i as i64 - last - 1) as u32);
                last = i as i64;
                if d.abs() > min_diff + 6 {
                    esc += 1;
                }
            } else {
                // The client keeps what it has; the next comparison is against that.
                self.codes[i] = held[i];
            }
        }
        let m = self.idx.len();
        let raw_mask = n.div_ceil(8);
        let use_sparse = sparse < raw_mask;
        let resid_bytes = m.div_ceil(2) + esc;
        let use_resid = resid_bytes < m;
        let mask_bytes = if use_sparse { sparse } else { raw_mask };
        let val_bytes = if use_resid { resid_bytes } else { m };
        if HLEN + mask_bytes + val_bytes >= HLEN_GEOM + n {
            scale = Scale::choose(&line.db);
            return self.emit_full(view_id, line, scale, geom);
        }
        let mut out = Vec::with_capacity(HLEN + mask_bytes + val_bytes);
        let mut flags = line.flags & (FLAG_TX_OVERLAP | FLAG_CLIPPED | FLAG_GAIN_CHANGED);
        if use_sparse {
            flags |= FLAG_MASK_SPARSE;
        }
        if use_resid {
            flags |= FLAG_VALUES_RESID;
        }
        self.header(&mut out, view_id, line, flags, scale, min_diff as u8, false);
        if use_sparse {
            out.extend_from_slice(&(m as u16).to_le_bytes());
            let mut last = -1i64;
            for &i in &self.idx {
                put_leb(&mut out, (i as i64 - last - 1) as u32);
                last = i as i64;
            }
        } else {
            let start = out.len();
            out.resize(start + raw_mask, 0);
            for &i in &self.idx {
                out[start + (i as usize >> 3)] |= 1 << (i & 7);
            }
        }
        if use_resid {
            let start = out.len();
            out.resize(start + m.div_ceil(2), 0);
            let mut escapes = Vec::with_capacity(esc);
            for (j, &d) in self.res.iter().enumerate() {
                let u = d.unsigned_abs() as i16 - min_diff;
                let nib = if u <= 6 {
                    (u as u8) | if d < 0 { 8 } else { 0 }
                } else {
                    escapes.push(self.vals[j]);
                    7
                };
                out[start + (j >> 1)] |= if j & 1 == 0 { nib } else { nib << 4 };
            }
            out.extend_from_slice(&escapes);
        } else {
            out.extend_from_slice(&self.vals);
        }
        Pending { bytes: out, full: false, codes: self.codes.clone(), scale, geom }
    }

    fn emit_full(&mut self, view_id: u16, line: &Line, scale: Scale, geom: (f64, f64)) -> Pending {
        let n = line.db.len();
        let mut out = Vec::with_capacity(HLEN_GEOM + n);
        let flags = FLAG_FULL | FLAG_GEOM | (line.flags & (FLAG_TX_OVERLAP | FLAG_CLIPPED | FLAG_GAIN_CHANGED));
        self.header(&mut out, view_id, line, flags, scale, 0, true);
        let codes: Vec<u8> = line.db.iter().map(|&v| scale.code(v, 0.0).0).collect();
        out.extend_from_slice(&codes);
        Pending { bytes: out, full: true, codes, scale, geom }
    }

    #[allow(clippy::too_many_arguments)]
    fn header(&self, out: &mut Vec<u8>, view_id: u16, line: &Line, flags: u8, scale: Scale, min_diff: u8, geom: bool) {
        out.push(TYPE);
        out.push(if geom { HLEN_GEOM } else { HLEN } as u8);
        out.extend_from_slice(&view_id.to_le_bytes());
        out.extend_from_slice(&self.seq.wrapping_add(1).to_le_bytes());
        out.push(flags);
        out.push(line.source);
        out.extend_from_slice(&(line.db.len() as u16).to_le_bytes());
        out.extend_from_slice(&scale.ref_cdb.to_le_bytes());
        out.push(scale.step_cdb);
        out.push(min_diff);
        out.push(line.frames.min(255) as u8);
        out.push(line.window.unwrap_or(255));
        out.extend_from_slice(&line.tick.to_le_bytes()[..6]);
        out.extend_from_slice(&0i16.to_le_bytes());
        out.push(line.lna_db as u8);
        out.push(line.windows_stitched);
        out.push(line.rx_filter);
        out.push(0);
        if geom {
            out.extend_from_slice(&line.first_px_hz.to_le_bytes());
            out.extend_from_slice(&line.hz_per_px.to_le_bytes());
        }
    }

    /// The frame was accepted for sending: the client will hold what it describes.
    pub fn commit(&mut self, p: Pending, interval_ms: u32) {
        self.held = Some(p.codes);
        self.scale = Some(p.scale);
        self.geom = p.geom;
        self.seq = self.seq.wrapping_add(1);
        self.force_full = false;
        self.since_full_ms = if p.full { 0 } else { self.since_full_ms.saturating_add(interval_ms) };
    }

    /// The frame was not sent: the next one must re-state everything.
    pub fn dropped(&mut self) {
        self.force_full = true;
    }
}

/// The client side (for tests, tools and the golden vectors): applies frames to what it holds.
#[derive(Default)]
pub struct Decoder {
    pub held: Vec<u8>,
    pub scale: Option<Scale>,
    pub seq: u16,
    pub synced: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum DecodeError {
    Short,
    Desync,
    Payload,
}

impl Decoder {
    pub fn apply(&mut self, f: &[u8]) -> Result<(), DecodeError> {
        if f.len() < HLEN || f[0] != TYPE {
            return Err(DecodeError::Short);
        }
        let hlen = f[1] as usize;
        if hlen < HLEN || hlen > f.len() {
            return Err(DecodeError::Short);
        }
        let seq = u16::from_le_bytes([f[4], f[5]]);
        let flags = f[6];
        let n = u16::from_le_bytes([f[8], f[9]]) as usize;
        let scale = Scale { ref_cdb: i16::from_le_bytes([f[10], f[11]]), step_cdb: f[12] };
        let min_diff = f[13] as i16;
        let p = &f[hlen..];
        if flags & FLAG_FULL != 0 {
            if p.len() != n {
                return Err(DecodeError::Payload);
            }
            self.held = p.to_vec();
            self.scale = Some(scale);
            self.seq = seq;
            self.synced = true;
            return Ok(());
        }
        if !self.synced || seq != self.seq.wrapping_add(1) || n != self.held.len() || Some(scale) != self.scale {
            self.synced = false;
            return Err(DecodeError::Desync);
        }
        let mut pos: usize;
        let mut idx = Vec::new();
        if flags & FLAG_MASK_SPARSE != 0 {
            let m =
                u16::from_le_bytes([*p.first().ok_or(DecodeError::Payload)?, *p.get(1).ok_or(DecodeError::Payload)?]);
            pos = 2;
            let mut last = -1i64;
            for _ in 0..m {
                let mut v = 0u32;
                let mut sh = 0;
                loop {
                    let b = *p.get(pos).ok_or(DecodeError::Payload)?;
                    pos += 1;
                    v |= ((b & 0x7f) as u32) << sh;
                    sh += 7;
                    if b & 0x80 == 0 {
                        break;
                    }
                }
                last += 1 + v as i64;
                idx.push(last as usize);
            }
        } else {
            let mb = n.div_ceil(8);
            if p.len() < mb {
                return Err(DecodeError::Payload);
            }
            for i in 0..n {
                if p[i >> 3] >> (i & 7) & 1 != 0 {
                    idx.push(i);
                }
            }
            pos = mb;
        }
        if idx.iter().any(|&i| i >= n) {
            return Err(DecodeError::Payload);
        }
        if flags & FLAG_VALUES_RESID != 0 {
            let m = idx.len();
            let nib_bytes = m.div_ceil(2);
            let mut e = pos + nib_bytes;
            for (j, &i) in idx.iter().enumerate() {
                let b = *p.get(pos + (j >> 1)).ok_or(DecodeError::Payload)?;
                let nib = if j & 1 == 0 { b & 15 } else { b >> 4 };
                let u = (nib & 7) as i16;
                if u == 7 {
                    self.held[i] = *p.get(e).ok_or(DecodeError::Payload)?;
                    e += 1;
                } else {
                    let c = self.held[i] as i16 + if nib & 8 != 0 { -1 } else { 1 } * (min_diff + u);
                    if !(0..=255).contains(&c) {
                        return Err(DecodeError::Payload);
                    }
                    self.held[i] = c as u8;
                }
            }
            pos = e;
        } else {
            for &i in &idx {
                self.held[i] = *p.get(pos).ok_or(DecodeError::Payload)?;
                pos += 1;
            }
        }
        if pos != p.len() {
            return Err(DecodeError::Payload);
        }
        self.seq = seq;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(db: Vec<f32>) -> Line {
        Line {
            source: 0,
            first_px_hz: 0.0,
            hz_per_px: 20_000.0,
            frames: 10,
            tick: 123,
            window: None,
            windows_stitched: 0,
            lna_db: 20,
            rx_filter: 0,
            flags: 0,
            db,
        }
    }

    /// A deterministic noisy spectrum with a few signals, drifting from line to line.
    fn spectrum(n: usize, t: u32, seed: &mut u64) -> Vec<f32> {
        (0..n)
            .map(|i| {
                *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let noise = ((*seed >> 33) as f32 / (1u64 << 31) as f32) * 6.0 - 3.0;
                let sig = if i % 97 == 0 { 40.0 + (t as f32 * 0.7).sin() * 10.0 } else { 0.0 };
                -120.0 + noise + sig
            })
            .collect()
    }

    #[test]
    fn deltas_stay_within_threshold_and_are_small() {
        let n = 1920;
        let thr = 200;
        let mut enc = Encoder::new();
        let mut dec = Decoder::default();
        let mut seed = 1;
        let (mut bytes, mut fulls) = (0usize, 0);
        for t in 0..200 {
            let l = line(spectrum(n, t, &mut seed));
            let p = enc.encode(7, &l, thr, 5000);
            bytes += p.bytes.len();
            fulls += p.full as usize;
            dec.apply(&p.bytes).expect("decode");
            enc.commit(p, 100);
            let s = dec.scale.unwrap();
            for (i, &v) in l.db.iter().enumerate() {
                let err = (s.db(dec.held[i]) - v).abs();
                assert!(err <= thr as f32 / 100.0 + s.step_cdb as f32 / 200.0 + 1e-3, "line {t} px {i}: {err}");
            }
        }
        // 200 lines at 10/s: 20 s.
        let kbps = bytes as f64 / 20.0 / 1000.0;
        eprintln!("1920 px, 10 lines/s, noisy band: {kbps:.1} kB/s, {fulls} full frames in 20 s");
        assert!(fulls <= 6, "{fulls} full frames");
        assert!(kbps < 12.0, "{kbps:.1} kB/s");
    }

    #[test]
    fn dropped_frame_forces_full_and_gap_desyncs() {
        let mut enc = Encoder::new();
        let mut dec = Decoder::default();
        let mut seed = 9;
        let p = enc.encode(1, &line(spectrum(256, 0, &mut seed)), 200, 5000);
        dec.apply(&p.bytes).unwrap();
        enc.commit(p, 100);
        let p = enc.encode(1, &line(spectrum(256, 1, &mut seed)), 200, 5000);
        assert!(!p.full);
        enc.dropped();
        let p = enc.encode(1, &line(spectrum(256, 2, &mut seed)), 200, 5000);
        assert!(p.full);
        dec.apply(&p.bytes).unwrap();
        enc.commit(p, 100);
        // A frame the client never sees: the next delta's sequence number shows the gap.
        let p = enc.encode(1, &line(spectrum(256, 3, &mut seed)), 200, 5000);
        enc.commit(p, 100);
        let p = enc.encode(1, &line(spectrum(256, 4, &mut seed)), 200, 5000);
        assert_eq!(dec.apply(&p.bytes), Err(DecodeError::Desync));
    }

    #[test]
    fn rising_signal_rekeys_instead_of_clamping() {
        let mut enc = Encoder::new();
        let mut db = vec![-120.0f32; 512];
        let p = enc.encode(1, &line(db.clone()), 200, 5000);
        enc.commit(p, 100);
        db[100] = 0.0; // a carrier appears 120 dB up
        let p = enc.encode(1, &line(db), 200, 5000);
        assert!(p.full);
    }
}
