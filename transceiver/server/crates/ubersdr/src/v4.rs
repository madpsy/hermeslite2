//! Audio protocol version 4: the change-tracked header (on PCM and Opus frames alike) and the lossless predictive
//! codec behind it, which replaced the zstd wrapper. Ported from the server's reference client
//! (`pcm_v4_header.go`, `pcm_v4_stream.go`, `pcm_predictive.go`), step for step: the predictor adapts from the
//! samples already decoded, so every detail of its integer arithmetic must match the server's or the stream decodes
//! as plausible noise rather than failing.
//!
//! The arithmetic wraps as Go's does; it never comes near doing so on a real stream, but a bad one must not panic.

use crate::{Error, pcm::Packet};

/// "PCM4", little-endian.
pub(crate) const MAGIC: u32 = 0x344D_4350;
/// A zstd frame: a server older than version 4 (or one asked for 1–3).
pub(crate) const ZSTD_MAGIC: u32 = 0xFD2F_B528;

const FLAG_ESCAPE: u8 = 1 << 7;
const FLAG_QUALITY: u8 = 1 << 6;
const FLAG_METADATA: u8 = 1 << 5;
const FLAG_SILENT: u8 = 1 << 4;
const FLAG_COUNT: u8 = 1 << 3;
const PROFILE_MASK: u8 = 0x07;
// Opus frames carry only these two, in the low bits, so they need no magic
const OPUS_FLAG_QUALITY: u8 = 1 << 0;
const OPUS_FLAG_METADATA: u8 = 1 << 1;
/// The codepoint for "radiod reported nothing" (-999 does not fit centidecibels in an i16).
const NO_READING: i16 = -32768;
/// The most samples a packet is believed to hold: a 20 ms packet of the widest IQ mode is 15 360.
const MAX_COUNT: u64 = 1 << 20;

/// Whether a binary frame starts with `magic`.
pub(crate) fn starts_with(pkt: &[u8], magic: u32) -> bool {
    pkt.len() >= 4 && u32::from_le_bytes([pkt[0], pkt[1], pkt[2], pkt[3]]) == magic
}

/// One packet's metadata, carried forward from the last resynchronisation point where the packet did not repeat
/// it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Header {
    pub utc_ns: u64,
    pub rate: u32,
    pub channels: u8,
    /// int16 samples in the body, both channels counted (PCM only).
    pub count: usize,
    pub power_dbfs: Option<f32>,
    pub noise_dbfs: Option<f32>,
    pub profile: u8,
    pub escape: bool,
    pub silent: bool,
}

/// Centidecibels to dB; None for no reading.
fn quality(q: i16) -> Option<f32> {
    (q != NO_READING).then(|| (q as f64 / 100.0) as f32)
}

/// Go's binary.Uvarint: the value and the bytes it took, None when malformed or cut short.
fn uvarint(b: &[u8]) -> Option<(u64, usize)> {
    let mut x = 0u64;
    let mut s = 0u32;
    for (i, &c) in b.iter().enumerate() {
        if i == 10 {
            return None;
        }
        if c < 0x80 {
            if i == 9 && c > 1 {
                return None;
            }
            return Some((x | (c as u64) << s, i + 1));
        }
        x |= ((c & 0x7f) as u64) << s;
        s += 7;
    }
    None
}

/// Go's binary.Varint (zigzag).
fn varint(b: &[u8]) -> Option<(i64, usize)> {
    let (ux, n) = uvarint(b)?;
    let mut x = (ux >> 1) as i64;
    if ux & 1 != 0 {
        x = !x;
    }
    Some((x, n))
}

fn bad(m: impl Into<String>) -> Error {
    Error::Protocol(m.into())
}

/// Reads one stream's headers, carrying forward what the server did not repeat. The PCM and Opus frames of a
/// socket need one each: the server tracks them separately.
#[derive(Default)]
pub struct HeaderDecoder {
    have_metadata: bool,
    last_ts: u64,
    rate: u32,
    channels: u8,
    count: usize,
    power: i16,
    noise: i16,
}

impl HeaderDecoder {
    /// The header of a PCM packet and the offset of its body.
    pub fn decode(&mut self, pkt: &[u8]) -> Result<(Header, usize), Error> {
        let mut h = Header::default();
        if pkt.len() < 5 {
            return Err(bad(format!("pcm v4 header: packet too short ({} bytes)", pkt.len())));
        }
        if !starts_with(pkt, MAGIC) {
            return Err(bad("pcm v4 header: bad magic"));
        }
        let flags = pkt[4];
        let mut off = 5;
        h.profile = flags & PROFILE_MASK;
        h.escape = flags & FLAG_ESCAPE != 0;
        h.silent = flags & FLAG_SILENT != 0;
        if h.escape && h.silent {
            return Err(bad("pcm v4 header: escape and silent are mutually exclusive"));
        }
        off = self.timestamp(pkt, off, flags & FLAG_METADATA != 0, "pcm")?;
        h.utc_ns = self.last_ts;

        if flags & FLAG_COUNT != 0 {
            let (count, n) = uvarint(&pkt[off..]).ok_or_else(|| bad("pcm v4 header: malformed sample count"))?;
            off += n;
            if count > MAX_COUNT {
                return Err(bad(format!("pcm v4 header: implausible sample count {count}")));
            }
            self.count = count as usize;
        }
        off = self.metadata(pkt, off, flags & FLAG_METADATA != 0, "pcm")?;
        off = self.quality(pkt, off, flags & FLAG_QUALITY != 0, "pcm")?;

        if self.rate == 0 || self.channels == 0 {
            return Err(bad(format!(
                "pcm v4 header: implausible metadata (rate {}, channels {})",
                self.rate, self.channels
            )));
        }
        if self.count == 0 {
            return Err(bad("pcm v4 header: implausible sample count 0"));
        }
        h.rate = self.rate;
        h.channels = self.channels;
        h.count = self.count;
        h.power_dbfs = quality(self.power);
        h.noise_dbfs = quality(self.noise);
        Ok((h, off))
    }

    /// The header of an Opus frame and the offset of the Opus packet: the same fields, encoded the same way, less
    /// what only the predictor needs (count, escape, silent, profile).
    pub fn decode_opus(&mut self, pkt: &[u8]) -> Result<(Header, usize), Error> {
        let mut h = Header::default();
        if pkt.len() < 2 {
            return Err(bad(format!("opus v4 header: packet too short ({} bytes)", pkt.len())));
        }
        let flags = pkt[0];
        if flags & !(OPUS_FLAG_QUALITY | OPUS_FLAG_METADATA) != 0 {
            return Err(bad(format!("opus v4 header: reserved flag bits set ({flags:#04x})")));
        }
        let mut off = 1;
        off = self.timestamp(pkt, off, flags & OPUS_FLAG_METADATA != 0, "opus")?;
        h.utc_ns = self.last_ts;
        off = self.metadata(pkt, off, flags & OPUS_FLAG_METADATA != 0, "opus")?;
        off = self.quality(pkt, off, flags & OPUS_FLAG_QUALITY != 0, "opus")?;
        if self.rate == 0 || self.channels == 0 {
            return Err(bad(format!(
                "opus v4 header: implausible metadata (rate {}, channels {})",
                self.rate, self.channels
            )));
        }
        h.rate = self.rate;
        h.channels = self.channels;
        h.power_dbfs = quality(self.power);
        h.noise_dbfs = quality(self.noise);
        Ok((h, off))
    }

    /// A full timestamp at a resynchronisation point, a delta from the last otherwise.
    fn timestamp(&mut self, pkt: &[u8], off: usize, absolute: bool, what: &str) -> Result<usize, Error> {
        if absolute {
            if pkt.len() < off + 8 {
                return Err(bad(format!("{what} v4 header: truncated timestamp")));
            }
            let b: [u8; 8] = pkt[off..off + 8].try_into().unwrap_or_default();
            self.last_ts = u64::from_le_bytes(b);
            return Ok(off + 8);
        }
        if !self.have_metadata {
            return Err(bad(format!(
                "{what} v4 header: delta packet before any resynchronisation point"
            )));
        }
        let (delta, n) =
            varint(&pkt[off..]).ok_or_else(|| bad(format!("{what} v4 header: malformed timestamp delta")))?;
        self.last_ts = (self.last_ts as i64).wrapping_add(delta) as u64;
        Ok(off + n)
    }

    fn metadata(&mut self, pkt: &[u8], mut off: usize, present: bool, what: &str) -> Result<usize, Error> {
        if present {
            let (rate, n) =
                uvarint(&pkt[off..]).ok_or_else(|| bad(format!("{what} v4 header: malformed sample rate")))?;
            off += n;
            if pkt.len() < off + 1 {
                return Err(bad(format!("{what} v4 header: truncated channel count")));
            }
            self.rate = u32::try_from(rate).unwrap_or(0);
            self.channels = pkt[off];
            self.have_metadata = true;
            Ok(off + 1)
        } else if !self.have_metadata {
            Err(bad(format!("{what} v4 header: payload before any metadata")))
        } else {
            Ok(off)
        }
    }

    fn quality(&mut self, pkt: &[u8], off: usize, present: bool, what: &str) -> Result<usize, Error> {
        if !present {
            return Ok(off);
        }
        if pkt.len() < off + 4 {
            return Err(bad(format!("{what} v4 header: truncated signal quality")));
        }
        self.power = i16::from_le_bytes([pkt[off], pkt[off + 1]]);
        self.noise = i16::from_le_bytes([pkt[off + 2], pkt[off + 3]]);
        Ok(off + 4)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The predictive codec
// ---------------------------------------------------------------------------------------------------------------

/// Taps are Q16.
const TAP_SHIFT: u32 = 16;
/// |tap| is held to 2^24.
const TAP_LIMIT: i64 = 1 << 24;
const LEAK_SHIFT_COMPLEX: u32 = 14;
const LEAK_SHIFT_REAL: u32 = 16;

/// A single order-16 complex filter, for IQ.
const PROFILE_IQ: u8 = 0;
/// Demodulated audio: a four-stage real cascade, orders 8/8/4/2.
const PROFILE_AUDIO: u8 = 1;
/// PROFILE_IQ on samples requantised to fewer bits, the shift leading the body (what min_margin asks for).
const PROFILE_IQ_SCALED: u8 = 2;
/// The largest shift the wire allows.
const MAX_SHIFT: u8 = 15;

/// -1, 0 or +1.
fn sign(v: i64) -> i64 {
    (v >> 63) | ((v.wrapping_neg() as u64) >> 63) as i64
}

/// v / 2^shift, to nearest, ties away from zero.
fn round_shift(v: i64, shift: u32) -> i64 {
    let m = v >> 63;
    let r = ((v ^ m).wrapping_sub(m)).wrapping_add(1 << (shift - 1)) >> shift;
    (r ^ m).wrapping_sub(m)
}

/// What the leak takes from a tap: its magnitude / 2^shift, truncated towards zero.
fn leak(w: i64, shift: u32) -> i64 {
    let m = w >> 63;
    ((((w ^ m).wrapping_sub(m)) >> shift) ^ m).wrapping_sub(m)
}

fn clamp_tap(w: i64) -> i64 {
    w.clamp(-TAP_LIMIT, TAP_LIMIT)
}

/// The history window: linear, several times the order, slid back when full.
fn history_len(order: usize) -> usize {
    (order * 8).max(64)
}

fn max_abs(taps: &[i64]) -> i64 {
    taps.iter().map(|w| w.wrapping_abs()).max().unwrap_or(0)
}

/// One sign-sign LMS complex filter. Taps oldest first: wr[j] weighs the history at idx-order+j.
struct ComplexStage {
    order: usize,
    mu: i64,
    wr: Vec<i64>,
    wi: Vec<i64>,
    /// This packet cannot drive a tap to the limit, so the clamp may be skipped (the result is the same).
    fast: bool,
    hr: Vec<i64>,
    hi: Vec<i64>,
    sr: Vec<i64>,
    si: Vec<i64>,
    idx: usize,
}

impl ComplexStage {
    fn new(order: usize, mu: i64) -> ComplexStage {
        let n = history_len(order);
        ComplexStage {
            order,
            mu,
            wr: vec![0; order],
            wi: vec![0; order],
            fast: false,
            hr: vec![0; n],
            hi: vec![0; n],
            sr: vec![0; n],
            si: vec![0; n],
            idx: order,
        }
    }

    fn predict(&self) -> (i64, i64) {
        let lo = self.idx - self.order;
        let (mut pr, mut pi) = (0i64, 0i64);
        for j in 0..self.order {
            let (br, bi) = (self.hr[lo + j], self.hi[lo + j]);
            let (w, wi) = (self.wr[j], self.wi[j]);
            pr = pr.wrapping_add(w.wrapping_mul(br).wrapping_sub(wi.wrapping_mul(bi)));
            pi = pi.wrapping_add(w.wrapping_mul(bi).wrapping_add(wi.wrapping_mul(br)));
        }
        (round_shift(pr, TAP_SHIFT), round_shift(pi, TAP_SHIFT))
    }

    /// The conjugate of the history's sign, as the complex LMS gradient has it. A zero error moves nothing.
    fn adapt(&mut self, er: i64, ei: i64) {
        if er == 0 && ei == 0 {
            return;
        }
        let mr = self.mu * sign(er);
        let mi = self.mu * sign(ei);
        let lo = self.idx - self.order;
        for j in 0..self.order {
            let hrs = self.sr[lo + j];
            let his = -self.si[lo + j];
            let a = self.wr[j] + mr * hrs - mi * his - leak(self.wr[j], LEAK_SHIFT_COMPLEX);
            let b = self.wi[j] + mr * his + mi * hrs - leak(self.wi[j], LEAK_SHIFT_COMPLEX);
            if self.fast {
                self.wr[j] = a;
                self.wi[j] = b;
            } else {
                self.wr[j] = clamp_tap(a);
                self.wi[j] = clamp_tap(b);
            }
        }
    }

    /// One update moves a tap by at most 2·mu, so with every tap 2·mu·steps from the limit the clamp is idle.
    fn begin_packet(&mut self, steps: usize) {
        let m = max_abs(&self.wr).max(max_abs(&self.wi));
        self.fast = m.saturating_add(2 * self.mu * steps as i64) <= TAP_LIMIT;
    }

    fn push(&mut self, xr: i64, xi: i64) {
        self.hr[self.idx] = xr;
        self.hi[self.idx] = xi;
        self.sr[self.idx] = sign(xr);
        self.si[self.idx] = sign(xi);
        self.idx += 1;
        if self.idx == self.hr.len() {
            let (n, i) = (self.order, self.idx);
            self.hr.copy_within(i - n..i, 0);
            self.hi.copy_within(i - n..i, 0);
            self.sr.copy_within(i - n..i, 0);
            self.si.copy_within(i - n..i, 0);
            self.idx = n;
        }
    }

    /// The encoder's direction, for stepping over samples already known (an escape, a silent packet).
    fn forward(&mut self, xr: i64, xi: i64) -> (i64, i64) {
        let (pr, pi) = self.predict();
        let (er, ei) = (xr.wrapping_sub(pr), xi.wrapping_sub(pi));
        self.adapt(er, ei);
        self.push(xr, xi);
        (er, ei)
    }

    fn inverse(&mut self, er: i64, ei: i64) -> (i64, i64) {
        let (pr, pi) = self.predict();
        let (xr, xi) = (er.wrapping_add(pr), ei.wrapping_add(pi));
        self.adapt(er, ei);
        self.push(xr, xi);
        (xr, xi)
    }
}

/// ComplexStage without the imaginary terms, for mono audio.
struct RealStage {
    order: usize,
    mu: i64,
    w: Vec<i64>,
    h: Vec<i64>,
    s: Vec<i64>,
    idx: usize,
    fast: bool,
}

impl RealStage {
    fn new(order: usize, mu: i64) -> RealStage {
        let n = history_len(order);
        RealStage {
            order,
            mu,
            w: vec![0; order],
            h: vec![0; n],
            s: vec![0; n],
            idx: order,
            fast: false,
        }
    }

    fn predict(&self) -> i64 {
        let lo = self.idx - self.order;
        let mut p = 0i64;
        for j in 0..self.order {
            p = p.wrapping_add(self.w[j].wrapping_mul(self.h[lo + j]));
        }
        round_shift(p, TAP_SHIFT)
    }

    fn adapt(&mut self, e: i64) {
        if e == 0 {
            return;
        }
        let m = self.mu * sign(e);
        let lo = self.idx - self.order;
        for j in 0..self.order {
            let w = self.w[j] + m * self.s[lo + j] - leak(self.w[j], LEAK_SHIFT_REAL);
            self.w[j] = if self.fast { w } else { clamp_tap(w) };
        }
    }

    fn begin_packet(&mut self, steps: usize) {
        self.fast = max_abs(&self.w).saturating_add(self.mu * steps as i64) <= TAP_LIMIT;
    }

    fn push(&mut self, x: i64) {
        self.h[self.idx] = x;
        self.s[self.idx] = sign(x);
        self.idx += 1;
        if self.idx == self.h.len() {
            let (n, i) = (self.order, self.idx);
            self.h.copy_within(i - n..i, 0);
            self.s.copy_within(i - n..i, 0);
            self.idx = n;
        }
    }

    fn forward(&mut self, x: i64) -> i64 {
        let e = x.wrapping_sub(self.predict());
        self.adapt(e);
        self.push(x);
        e
    }

    fn inverse(&mut self, e: i64) -> i64 {
        let x = e.wrapping_add(self.predict());
        self.adapt(e);
        self.push(x);
        x
    }
}

/// Rice-coded residuals: [k u8], then each zigzagged value as its high part in unary (ones, a zero stop) and its
/// low k bits raw, least significant bit first.
fn rice_decode(src: &[u8], out: &mut [i32]) -> Result<(), Error> {
    let Some((&k, src)) = src.split_first() else {
        return Err(bad("rice: empty bitstream"));
    };
    let k = k as u32;
    if k > 30 {
        return Err(bad(format!("rice: invalid k {k}")));
    }
    let mut acc = 0u64;
    let mut nbits = 0u32;
    let mut i = 0usize;
    let refill = |acc: &mut u64, nbits: &mut u32, i: &mut usize| {
        while *nbits <= 56 && *i < src.len() {
            *acc |= (src[*i] as u64) << *nbits;
            *i += 1;
            *nbits += 8;
        }
    };
    refill(&mut acc, &mut nbits, &mut i);
    let mask = (1u64 << k) - 1;

    for (j, o) in out.iter_mut().enumerate() {
        if nbits < 48 {
            refill(&mut acc, &mut nbits, &mut i);
        }
        // the run of ones; bits past nbits read as zero, so a run to the end continues after a refill
        let mut q = 0u64;
        loop {
            let c = (!acc).trailing_zeros();
            if c < nbits {
                q += c as u64;
                acc = acc.checked_shr(c + 1).unwrap_or(0);
                nbits -= c + 1;
                break;
            }
            if i >= src.len() {
                return Err(bad(format!("rice: truncated at value {j}")));
            }
            q += nbits as u64;
            acc = 0;
            nbits = 0;
            refill(&mut acc, &mut nbits, &mut i);
        }
        if nbits < k {
            refill(&mut acc, &mut nbits, &mut i);
        }
        if nbits < k {
            return Err(bad(format!("rice: truncated remainder at value {j}")));
        }
        let u = (q as u32) << k | (acc & mask) as u32;
        acc >>= k;
        nbits -= k;
        *o = (u >> 1) as i32 ^ -((u & 1) as i32);
    }
    Ok(())
}

/// The decoder for one profile: its stages carry the adaptation of every sample so far, so it belongs to one
/// stream.
struct Codec {
    profile: u8,
    complex: Vec<ComplexStage>,
    real: Vec<RealStage>,
    res: Vec<i32>,
}

impl Codec {
    /// An unknown profile is an error: the wrong predictor would decode noise and call it audio.
    fn new(profile: u8) -> Result<Codec, Error> {
        let (complex, orders, mus): (bool, &[usize], &[i64]) = match profile {
            PROFILE_IQ | PROFILE_IQ_SCALED => (true, &[16], &[16]),
            PROFILE_AUDIO => (false, &[8, 8, 4, 2], &[16, 16, 32, 32]),
            p => return Err(bad(format!("predictive codec: unknown profile id {p}"))),
        };
        let mut c = Codec {
            profile,
            complex: Vec::new(),
            real: Vec::new(),
            res: Vec::new(),
        };
        for (&o, &m) in orders.iter().zip(mus) {
            if complex {
                c.complex.push(ComplexStage::new(o, m));
            } else {
                c.real.push(RealStage::new(o, m));
            }
        }
        Ok(c)
    }

    fn step(&self) -> usize {
        if self.complex.is_empty() { 1 } else { 2 }
    }

    fn begin_packet(&mut self, steps: usize) {
        self.complex.iter_mut().for_each(|s| s.begin_packet(steps));
        self.real.iter_mut().for_each(|s| s.begin_packet(steps));
    }

    /// The cascade in the encoder's direction over one sample position.
    fn forward(&mut self, mut a: i64, mut b: i64) {
        if !self.complex.is_empty() {
            for s in &mut self.complex {
                (a, b) = s.forward(a, b);
            }
        } else {
            for s in &mut self.real {
                a = s.forward(a);
            }
        }
    }

    /// Steps the filters over `count` zeros, as the encoder did for a silent packet.
    fn advance_silence(&mut self, count: usize) -> Result<(), Error> {
        let step = self.step();
        if count == 0 {
            return Err(bad("predictive codec: empty packet"));
        }
        if !count.is_multiple_of(step) {
            return Err(bad(format!(
                "predictive codec: {count} samples is not a whole number of {step}-channel frames"
            )));
        }
        self.begin_packet(count / step);
        for _ in (0..count).step_by(step) {
            self.forward(0, 0);
        }
        Ok(())
    }

    /// One packet body: Rice-coded residuals, or with `escape` the samples verbatim (little-endian i16), the
    /// filters still stepped over them.
    fn decode_body(&mut self, body: &[u8], count: usize, escape: bool) -> Result<Vec<i16>, Error> {
        let step = self.step();
        if count == 0 || !count.is_multiple_of(step) {
            return Err(bad(format!(
                "predictive codec: bad sample count {count} for {step}-channel profile"
            )));
        }
        let mut out = vec![0i16; count];
        if escape {
            if body.len() < count * 2 {
                return Err(bad(format!(
                    "predictive codec: escape payload truncated ({} bytes for {count} samples)",
                    body.len() + 1
                )));
            }
            for (o, b) in out.iter_mut().zip(body.as_chunks::<2>().0) {
                *o = i16::from_le_bytes(*b);
            }
            self.begin_packet(count / step);
            for f in out.chunks_exact(step) {
                self.forward(f[0] as i64, if step == 2 { f[1] as i64 } else { 0 });
            }
            return Ok(out);
        }

        let mut res = std::mem::take(&mut self.res);
        res.resize(count, 0);
        let r = rice_decode(body, &mut res);
        if let Err(e) = r {
            self.res = res;
            return Err(e);
        }
        self.begin_packet(count / step);
        if !self.complex.is_empty() {
            for (o, e) in out.as_chunks_mut::<2>().0.iter_mut().zip(res.as_chunks::<2>().0) {
                let (mut a, mut b) = (e[0] as i64, e[1] as i64);
                // the last stage to predict is the first undone
                for s in self.complex.iter_mut().rev() {
                    (a, b) = s.inverse(a, b);
                }
                o[0] = a as i16;
                o[1] = b as i16;
            }
        } else {
            for (o, &e) in out.iter_mut().zip(res.iter()) {
                let mut a = e as i64;
                for s in self.real.iter_mut().rev() {
                    a = s.inverse(a);
                }
                *o = a as i16;
            }
        }
        self.res = res;
        Ok(out)
    }
}

/// Undoes the reduced-depth scale, saturating rather than wrapping.
fn restore(samples: &mut [i16], shift: u32) {
    if shift == 0 {
        return;
    }
    for v in samples {
        *v = ((*v as i32) << shift).clamp(-32768, 32767) as i16;
    }
}

/// The version 4 PCM packets of one socket: header, profile and predictor state. Every packet must pass through
/// it, used or not, or the predictor falls out of step with the server's.
pub struct PcmV4Decoder {
    header: HeaderDecoder,
    codec: Option<Codec>,
}

impl Default for PcmV4Decoder {
    fn default() -> Self {
        PcmV4Decoder::new()
    }
}

impl PcmV4Decoder {
    pub fn new() -> PcmV4Decoder {
        PcmV4Decoder {
            header: HeaderDecoder::default(),
            codec: None,
        }
    }

    /// The header and the samples (interleaved I/Q with two channels).
    pub fn decode_samples(&mut self, pkt: &[u8]) -> Result<(Header, Vec<i16>), Error> {
        let (h, mut off) = self.header.decode(pkt)?;
        // the packet names its profile; a new one is a new predictor, as on the server
        if self.codec.as_ref().is_none_or(|c| c.profile != h.profile) {
            self.codec = Some(Codec::new(h.profile)?);
        }
        let Some(codec) = self.codec.as_mut() else {
            return Err(bad("pcm v4: no codec"));
        };
        if h.silent {
            if pkt.len() != off {
                return Err(bad(format!(
                    "pcm v4: silent packet carries {} bytes of body",
                    pkt.len() - off
                )));
            }
            codec.advance_silence(h.count)?;
            let n = h.count;
            return Ok((h, vec![0; n]));
        }
        // the shift leads the body of a scaled packet
        let mut shift = 0;
        if h.profile == PROFILE_IQ_SCALED {
            let Some(&s) = pkt.get(off) else {
                return Err(bad("pcm v4: scaled packet carries no shift"));
            };
            if s > MAX_SHIFT {
                return Err(bad(format!("pcm v4: shift {s} out of range")));
            }
            shift = s as u32;
            off += 1;
        }
        let mut samples = codec.decode_body(&pkt[off..], h.count, h.escape)?;
        // last of all: the predictor ran on the quantised values, as the server's did
        restore(&mut samples, shift);
        Ok((h, samples))
    }

    /// One packet as audio.
    pub fn decode(&mut self, pkt: &[u8]) -> Result<Packet, Error> {
        let (h, s) = self.decode_samples(pkt)?;
        Ok(Packet {
            utc_ns: h.utc_ns,
            rate: h.rate,
            channels: h.channels,
            samples: s.iter().map(|&x| x as f32 / 32768.0).collect(),
            power_dbfs: h.power_dbfs,
            noise_dbfs: h.noise_dbfs,
        })
    }
}

/// The Opus frames of one socket: their headers, and libopus rebuilt when the rate or channels change.
#[derive(Default)]
pub struct OpusV4Decoder {
    header: HeaderDecoder,
    opus: Option<(u32, u8, opus::Decoder)>,
    buf: Vec<f32>,
}

/// The longest Opus frame, 120 ms at 48 kHz, per channel.
const MAX_OPUS_FRAME: usize = 5760;

impl OpusV4Decoder {
    pub fn new() -> OpusV4Decoder {
        OpusV4Decoder::default()
    }

    /// The header alone (it must be read for every frame: the next one's delta builds on it).
    pub fn header(&mut self, frame: &[u8]) -> Result<(Header, usize), Error> {
        let (h, off) = self.header.decode_opus(frame)?;
        if off >= frame.len() {
            return Err(bad(format!("opus frame: header consumed all {} bytes", frame.len())));
        }
        Ok((h, off))
    }

    /// One frame as audio, decoded at the stream's rate.
    pub fn decode(&mut self, frame: &[u8]) -> Result<Packet, Error> {
        let (h, off) = self.header(frame)?;
        let channels = match h.channels {
            1 => opus::Channels::Mono,
            2 => opus::Channels::Stereo,
            c => return Err(bad(format!("opus frame: {c} channels"))),
        };
        if self
            .opus
            .as_ref()
            .is_none_or(|(r, c, _)| *r != h.rate || *c != h.channels)
        {
            self.opus = None;
            let d = opus::Decoder::new(h.rate, channels)
                .map_err(|e| bad(format!("opus decoder for {} Hz: {e}", h.rate)))?;
            self.opus = Some((h.rate, h.channels, d));
        }
        let Some((_, _, dec)) = self.opus.as_mut() else {
            return Err(bad("opus: no decoder"));
        };
        self.buf.resize(MAX_OPUS_FRAME * h.channels as usize, 0.0);
        let n = dec
            .decode_float(&frame[off..], &mut self.buf, false)
            .map_err(|e| bad(format!("opus: {e}")))?;
        let samples = self.buf[..n * h.channels as usize].to_vec();
        Ok(Packet {
            utc_ns: h.utc_ns,
            rate: h.rate,
            channels: h.channels,
            samples,
            power_dbfs: h.power_dbfs,
            noise_dbfs: h.noise_dbfs,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1797509027220381271;

    fn data(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    /// [u32 len][bytes]...
    fn packets(name: &str) -> Vec<Vec<u8>> {
        let d = data(&format!("{name}.pkts"));
        let mut out = Vec::new();
        let mut i = 0;
        while i < d.len() {
            let n = u32::from_le_bytes(d[i..i + 4].try_into().unwrap()) as usize;
            out.push(d[i + 4..i + 4 + n].to_vec());
            i += 4 + n;
        }
        out
    }

    /// What the server's own decoder returned for each packet.
    struct Want {
        ts: u64,
        rate: u32,
        channels: u8,
        power: f32,
        noise: f32,
        samples: Vec<i16>,
    }

    fn wants(name: &str) -> Vec<Want> {
        let d = data(&format!("{name}.want"));
        let mut out = Vec::new();
        let mut i = 0;
        let u32_at = |i: usize| u32::from_le_bytes(d[i..i + 4].try_into().unwrap());
        while i < d.len() {
            let ts = u64::from_le_bytes(d[i..i + 8].try_into().unwrap());
            let rate = u32_at(i + 8);
            let channels = d[i + 12];
            let power = f32::from_bits(u32_at(i + 13));
            let noise = f32::from_bits(u32_at(i + 17));
            let n = u32_at(i + 21) as usize;
            let samples = d[i + 25..i + 25 + 2 * n]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| i16::from_le_bytes(*b))
                .collect();
            out.push(Want {
                ts,
                rate,
                channels,
                power,
                noise,
                samples,
            });
            i += 25 + 2 * n;
        }
        out
    }

    fn reading(v: f32) -> Option<f32> {
        (v > -998.0).then_some(v)
    }

    /// Every packet of a set through one decoder, against the server's own decode.
    fn check_pcm(name: &str) -> Vec<Header> {
        let mut d = PcmV4Decoder::new();
        let mut headers = Vec::new();
        for (i, (p, w)) in packets(name).iter().zip(wants(name)).enumerate() {
            let (h, s) = d.decode_samples(p).unwrap_or_else(|e| panic!("{name} #{i}: {e}"));
            assert_eq!(
                (h.utc_ns, h.rate, h.channels),
                (w.ts, w.rate, w.channels),
                "{name} #{i}"
            );
            assert_eq!(
                (h.power_dbfs, h.noise_dbfs),
                (reading(w.power), reading(w.noise)),
                "{name} #{i}"
            );
            assert!(s == w.samples, "{name} #{i}: samples differ");
            headers.push(h);
        }
        assert!(!headers.is_empty());
        headers
    }

    #[test]
    fn audio_lossless() {
        let h = check_pcm("v4_audio12k");
        assert_eq!(h.len(), 6);
        assert!(h.iter().all(|h| h.profile == PROFILE_AUDIO && h.count == 240));
        // a silent packet, an escaped one, timestamps by delta (one 123 ns late, one 7 ns early)
        assert!(h[2].silent && h[3].escape);
        assert_eq!(h[3].utc_ns, T0 + 60_000_000 + 123);
        assert_eq!(h[5].utc_ns, T0 + 100_000_000 - 7);
        assert_eq!((h[0].power_dbfs, h[0].noise_dbfs), (Some(-40.5), Some(-100.25)));
        assert_eq!(h[2].power_dbfs, None);
    }

    #[test]
    fn iq_lossless() {
        let h = check_pcm("v4_iq48k");
        assert!(
            h.iter()
                .all(|h| h.profile == PROFILE_IQ && h.count == 1920 && h.channels == 2 && h.rate == 48000)
        );
    }

    #[test]
    fn iq_reduced_depth() {
        for (name, shift) in [("v4_iq48k_m15", 1u8), ("v4_iq48k_m10", 2)] {
            let h = check_pcm(name);
            assert!(h.iter().all(|h| h.profile == PROFILE_IQ_SCALED), "{name}");
            // the shift travels in each packet, ahead of the body
            let mut hd = HeaderDecoder::default();
            for p in packets(name) {
                let (_, off) = hd.decode(&p).unwrap();
                assert_eq!(p[off], shift, "{name}");
            }
        }
        // the margin made a difference: the lossy decode is not the lossless one
        assert!(wants("v4_iq48k_m15")[0].samples != wants("v4_iq48k_m10")[0].samples);
    }

    #[test]
    fn mode_and_margin_changes_in_one_stream() {
        let h = check_pcm("v4_switch");
        let profiles: Vec<u8> = h.iter().map(|h| h.profile).collect();
        assert_eq!(profiles, [1, 1, 0, 2, 0, 1]);
        assert_eq!(
            h.iter().map(|h| h.rate).collect::<Vec<_>>(),
            [12000, 12000, 48000, 48000, 48000, 12000]
        );
    }

    #[test]
    fn opus_frames() {
        let mut d = OpusV4Decoder::new();
        let frames = packets("v4_opus12k");
        let want = wants("v4_opus12k");
        assert_eq!(frames.len(), 4);
        for (i, (f, w)) in frames.iter().zip(&want).enumerate() {
            // no magic: the first byte is the flags, only the low two bits
            assert!(f[0] <= 3 && !starts_with(f, MAGIC));
            let p = d.decode(f).unwrap();
            assert_eq!((p.utc_ns, p.rate, p.channels), (w.ts, 12000, 1), "#{i}");
            assert_eq!((p.power_dbfs, p.noise_dbfs), (Some(-50.25), Some(-110.0)));
            assert_eq!(p.samples.len(), 240);
            assert_eq!(p.samples.len(), w.samples.len());
            // libopus here and libopus under Go agree to within a few LSB (float against int16 output)
            let worst = p
                .samples
                .iter()
                .zip(&w.samples)
                .map(|(a, &b)| (a * 32768.0 - b as f32).abs())
                .fold(0.0, f32::max);
            assert!(worst <= 2.0, "#{i}: {worst}");
        }
        assert_eq!(frames[0][0], OPUS_FLAG_METADATA | OPUS_FLAG_QUALITY);
        assert_eq!(frames[1][0], 0);
    }

    #[test]
    fn opus_headers_rejected() {
        let mut d = OpusV4Decoder::new();
        assert!(d.header(&[0x00, 0x02]).is_err()); // a delta before any metadata
        assert!(d.header(&[0x04, 0x00]).is_err()); // reserved bit
        assert!(d.header(&[0x02]).is_err());
        let mut f = vec![0x02];
        f.extend(T0.to_le_bytes());
        f.extend([0xe0, 0x5d, 1]); // 12000, mono
        assert!(d.header(&f).is_err()); // nothing after the header
        f.push(0xf8);
        let (h, off) = d.header(&f).unwrap();
        assert_eq!((h.rate, h.channels, off, h.power_dbfs), (12000, 1, 12, Some(0.0)));
    }

    #[test]
    fn pcm_headers_rejected() {
        let mut d = PcmV4Decoder::new();
        let first = packets("v4_audio12k");
        // a delta packet with no resynchronisation point before it
        assert!(d.decode(&first[1]).is_err());
        assert!(d.decode(b"PCM").is_err());
        assert!(d.decode(b"XXXX\x20").is_err());
        let mut both = first[0].clone();
        both[4] |= FLAG_ESCAPE | FLAG_SILENT;
        assert!(d.decode(&both).is_err());
        let mut unknown = first[0].clone();
        unknown[4] = (unknown[4] & !PROFILE_MASK) | 5;
        assert!(d.decode(&unknown).is_err());
        let mut cut = first[0].clone();
        cut.truncate(cut.len() - 40);
        assert!(PcmV4Decoder::new().decode(&cut).is_err());
        // silent with a body
        let mut silent = vec![
            0x50,
            0x43,
            0x4d,
            0x34,
            FLAG_SILENT | FLAG_METADATA | FLAG_COUNT | PROFILE_AUDIO,
        ];
        silent.extend(T0.to_le_bytes());
        silent.extend([0xf0, 0x01, 0xe0, 0x5d, 1]); // 240, 12000, mono
        assert_eq!(PcmV4Decoder::new().decode(&silent).unwrap().samples, vec![0.0; 240]);
        silent.push(0);
        assert!(PcmV4Decoder::new().decode(&silent).is_err());
    }

    #[test]
    fn varints() {
        assert_eq!(uvarint(&[0xe0, 0x5d]), Some((12000, 2)));
        assert_eq!(uvarint(&[0x80]), None);
        assert_eq!(uvarint(&[]), None);
        assert_eq!(uvarint(&[0xff; 11]), None);
        assert_eq!(
            uvarint(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01]),
            Some((u64::MAX, 10))
        );
        assert_eq!(
            uvarint(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x02]),
            None
        );
        assert_eq!(varint(&[0x01]), Some((-1, 1)));
        assert_eq!(varint(&[0xf6, 0x01]), Some((123, 2)));
        assert_eq!(varint(&[0x0d]), Some((-7, 1)));
    }

    #[test]
    fn integer_helpers_match_go() {
        assert_eq!((sign(-5), sign(0), sign(7), sign(i64::MIN)), (-1, 0, 1, -1));
        assert_eq!(round_shift(3 << 15, 16), 2); // 1.5 rounds away from zero
        assert_eq!(round_shift(-(3 << 15), 16), -2);
        assert_eq!(round_shift((1 << 15) - 1, 16), 0);
        assert_eq!(leak(-(1 << 14) - 1, 14), -1);
        assert_eq!(leak((1 << 14) - 1, 14), 0);
        assert_eq!(leak(-1, 14), 0); // not the -1 an arithmetic shift gives
        let mut s = [16384i16, -16384, 1, -1];
        restore(&mut s, 2);
        assert_eq!(s, [32767, -32768, 4, -4]);
        let mut r = [0i32; 3];
        // k = 1: 0 -> "0"+"0"; -1 (zigzag 1) -> "0"+"1"; 1 (zigzag 2) -> "10"+"0"
        assert!(rice_decode(&[1, 0b0001_1000, 0], &mut r).is_ok());
        assert_eq!(r, [0, -1, 1]);
        assert!(rice_decode(&[31, 0], &mut r).is_err());
        assert!(rice_decode(&[], &mut r).is_err());
        assert!(rice_decode(&[0, 0xff], &mut r).is_err());
    }
}
