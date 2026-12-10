//! The receive stream: `KOD1` datagrams carrying `KOW2` frames of 16-word groups (DDC data, markers, SYNCs and
//! full-band snapshots), validated and decoded.
//!
//! The radio sends UDP without checksums, so every datagram is checked before anything in it is used; a datagram
//! that fails is dropped whole and counted as corrupt. Each DDC's samples are held back from one SYNC to the next,
//! so groups lost in the network (or dropped by the radio's packer) are replaced by exactly the right number of
//! zeros, and sample n of an epoch is always the n-th sample the DDC produced after its marker.
//!
//! Formats: `gateware/README.md` (Stream format), `gateware/tx/protocol.md` (snapshots).

use crate::proto::{DdcCfg, GROUP_SAMPLES, MANTISSA_BITS};
use num_complex::Complex32;

pub const MAX_DDC: usize = 10;
pub const SNAP_SAMPLES: usize = 16_384;
pub const SNAP_CHUNKS: u16 = 547;
const SNAP_TAG: u32 = 15;
const KOD1_HDR: usize = 12;
const KOW2_HDR: usize = 24;

/// A DDC's run of samples between two markers: its configuration and the ADC tick at its release.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Epoch {
    pub ddc: u8,
    pub epoch: u8,
    pub cfg: DdcCfg,
    /// ADC tick (48 bits) at the marker's release.
    pub tick: u64,
}

/// One full-band snapshot: 16,384 consecutive real ADC samples (12-bit values in i16), from `tick`.
pub struct Snapshot {
    pub tick: u64,
    pub samples: Box<[i16; SNAP_SAMPLES]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Datagrams missing from the sequence.
    Lost(u32),
    /// A datagram failed validation and was dropped.
    Corrupt(&'static str),
    /// Groups missing in one DDC at a SYNC, replaced by zeros.
    GroupsMissing { ddc: u8, groups: u32 },
    /// A DDC's SYNC didn't match its marker: its samples are dropped until the next marker.
    Desync { ddc: u8 },
    /// A new marker: the DDC starts a new epoch.
    Marker { ddc: u8 },
    /// A snapshot was discarded (a chunk missing or out of order).
    SnapshotIncomplete,
}

/// What the decoder delivers. Called from the radio's receive thread.
pub trait Sink {
    /// Samples `first_sample..` of the DDC's current epoch, scaled to ±1.0 full scale.
    fn iq(&mut self, epoch: &Epoch, first_sample: u64, data: &[Complex32]);
    fn snapshot(&mut self, snap: Snapshot);
    /// The ADC status of the last complete 2^16-tick window: `window` = tick / 2^16 at its end, the window's peak
    /// magnitude (of 2047) and the radio's wrapping count of clipped samples.
    fn adc_status(&mut self, window: u32, peak: u16, clips_total: u16);
    fn event(&mut self, ev: Event);
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub datagrams: u64,
    pub lost: u64,
    pub corrupt: u64,
    pub groups_missing: u64,
    pub desyncs: u64,
    pub snapshots: u64,
    pub snapshots_incomplete: u64,
}

#[derive(Default)]
struct Ddc {
    epoch: Option<Epoch>,
    /// Data groups since the marker (compared with the SYNCs' group numbers, mod 2^16).
    groups: u32,
    /// Samples committed since the marker.
    committed: u64,
    stage: Vec<Complex32>,
    /// Where in `stage` a datagram loss happened (the zeros for missing groups go there).
    loss_at: Option<usize>,
}

struct SnapAsm {
    tick: u64,
    next: u16,
    buf: Box<[i16; SNAP_SAMPLES]>,
}

pub struct Decoder {
    ddc: [Ddc; MAX_DDC],
    snap: Option<SnapAsm>,
    spare: Option<Box<[i16; SNAP_SAMPLES]>>,
    last_seq: Option<u32>,
    next_index: Option<u32>,
    pub stats: Stats,
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

fn rd32(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]])
}

/// The marker's fields: `{tag, F, epoch, cfg[23:8]}, {cfg[7:0], 7'0, cfg[24], tick[47:32]}, tick[31:0]`.
fn marker_fields(g: &[u32]) -> (u8, u32, u64) {
    let epoch = ((g[0] >> 16) & 0xff) as u8;
    let cfg = ((g[0] & 0xffff) << 8) | (g[1] >> 24) | (((g[1] >> 16) & 1) << 24);
    let tick = (((g[1] & 0xffff) as u64) << 32) | g[2] as u64;
    (epoch, cfg, tick)
}

/// Decode one DDC data group into `out`: S pairs of M-bit fields after the 8-bit header, MSB first, each pair
/// (imaginary, real), value = sign-extended mantissa << e, scaled so that 32,768 is full scale.
pub fn decode_group(g: &[u32], code: usize, out: &mut Vec<Complex32>) {
    let e = (g[0] >> 24) & 15;
    let m = MANTISSA_BITS[code] as u32;
    let s = GROUP_SAMPLES[code];
    let scale = (1u32 << e) as f32 / 32_768.0;
    if m == 16 {
        // Fields are big-endian halfwords at byte offset 1 + 2k of the group's big-endian bytes.
        let mut b = [0u8; 64];
        for (i, w) in g.iter().enumerate() {
            b[4 * i..4 * i + 4].copy_from_slice(&w.to_be_bytes());
        }
        for k in 0..s {
            let im = i16::from_be_bytes([b[1 + 4 * k], b[2 + 4 * k]]);
            let re = i16::from_be_bytes([b[3 + 4 * k], b[4 + 4 * k]]);
            out.push(Complex32::new(re as f32 * scale, im as f32 * scale));
        }
        return;
    }
    let field = |n: usize| -> i32 {
        // Bits 8 + n·m .. of the 512-bit big-endian group.
        let start = 8 + n * m as usize;
        let mut v: u64 = 0;
        let w = start / 32;
        v |= (g[w] as u64) << 32;
        if w + 1 < 16 {
            v |= g[w + 1] as u64;
        }
        let off = start % 32;
        let raw = ((v << off) >> (64 - m)) as i64;
        let signed = (raw << (64 - m)) >> (64 - m);
        signed as i32
    };
    for k in 0..s {
        let im = field(2 * k) << e;
        let re = field(2 * k + 1) << e;
        out.push(Complex32::new(re as f32 / 32_768.0, im as f32 / 32_768.0));
    }
}

impl Decoder {
    pub fn new() -> Decoder {
        Decoder {
            ddc: Default::default(),
            snap: None,
            spare: None,
            last_seq: None,
            next_index: None,
            stats: Stats::default(),
        }
    }

    /// The epoch a DDC is currently in, if it has seen a marker.
    pub fn epoch(&self, ddc: usize) -> Option<&Epoch> {
        self.ddc.get(ddc).and_then(|d| d.epoch.as_ref())
    }

    /// Check a `KOD1`/`KOW2` datagram completely before anything in it is used.
    fn validate(&self, d: &[u8]) -> Result<(), &'static str> {
        if d.len() < KOD1_HDR + KOW2_HDR || &d[..4] != b"KOD1" {
            return Err("header");
        }
        if u16::from_le_bytes([d[8], d[9]]) != 0 || u16::from_le_bytes([d[10], d[11]]) as usize != d.len() - KOD1_HDR
        {
            return Err("KOD1 length");
        }
        if &d[12..16] != b"KOW2" {
            return Err("frame magic");
        }
        let nw = rd32(d, 32) as usize;
        if nw % 16 != 0 || KOD1_HDR + KOW2_HDR + 4 * nw != d.len() {
            return Err("KOW2 length");
        }
        let seq = rd32(d, 4);
        if let (Some(ls), Some(ni)) = (self.last_seq, self.next_index)
            && seq == ls.wrapping_add(1)
            && rd32(d, 28) != ni
        {
            return Err("word index");
        }
        // Mantissa codes as markers inside this datagram would leave them.
        let mut code: [Option<usize>; MAX_DDC] = [None; MAX_DDC];
        for (i, c) in code.iter_mut().enumerate() {
            *c = self.ddc[i].epoch.map(|e| mantissa_index(e.cfg.bits));
        }
        let mut snap_open = self.snap.as_ref().map(|s| s.next);
        let mut g = [0u32; 16];
        for k in 0..nw / 16 {
            for (j, w) in g.iter_mut().enumerate() {
                *w = rd32(d, 36 + 4 * (16 * k + j));
            }
            let tag = (g[0] >> 28) as usize;
            let e = (g[0] >> 24) & 15;
            if tag as u32 == SNAP_TAG {
                match e {
                    3 => {
                        if g[1] >> 16 != 0 || g[3] != SNAP_SAMPLES as u32 || g[4..].iter().any(|&w| w != 0) {
                            return Err("snapshot header");
                        }
                        snap_open = Some(0);
                    }
                    1 => {
                        let idx = g[0] & 0xffff;
                        if idx >= SNAP_CHUNKS as u32 {
                            return Err("snapshot chunk index");
                        }
                        for (j, &w) in g[1..].iter().enumerate() {
                            for (h, v) in [(0, (w >> 16) as u16), (1, w as u16)] {
                                let n = 30 * idx as usize + 2 * j + h;
                                let ok = if n < SNAP_SAMPLES {
                                    let t = (v as i16) >> 11; // a 12-bit value: the top five bits all equal
                                    t == 0 || t == -1
                                } else {
                                    v == 0
                                };
                                if !ok {
                                    return Err("snapshot sample");
                                }
                            }
                        }
                        if snap_open == Some(idx as u16) {
                            snap_open = Some(idx as u16 + 1);
                        }
                    }
                    _ => return Err("snapshot group type"),
                }
                continue;
            }
            if tag >= MAX_DDC {
                return Err("DDC tag");
            }
            match e {
                15 => {
                    let (_, cfg, _) = marker_fields(&g);
                    if g[3..].iter().any(|&w| w != 0) {
                        return Err("marker padding");
                    }
                    match DdcCfg::from_word(cfg) {
                        Some(c) => code[tag] = Some(mantissa_index(c.bits)),
                        None => return Err("marker cfg"),
                    }
                }
                14 => {
                    if g[1..].iter().any(|&w| w != 0) {
                        return Err("SYNC padding");
                    }
                }
                _ => {
                    if let Some(c) = code[tag] {
                        let m = MANTISSA_BITS[c] as u32;
                        if e > 16 - m {
                            return Err("exponent");
                        }
                        let used = 8 + 2 * GROUP_SAMPLES[c] as u32 * m;
                        // Padding bits at the end of the 512-bit group must be zero.
                        let pad = 512 - used;
                        let mut bad = false;
                        let full_words = pad / 32;
                        for w in &g[16 - full_words as usize..] {
                            bad |= *w != 0;
                        }
                        let rem = pad % 32;
                        if rem > 0 {
                            bad |= g[15 - full_words as usize] & ((1u32 << rem) - 1) != 0;
                        }
                        if bad {
                            return Err("data padding");
                        }
                    }
                }
            }
        }
        let _ = snap_open;
        Ok(())
    }

    /// Feed one datagram from the radio's port 1024 (stream datagrams only).
    pub fn datagram(&mut self, d: &[u8], sink: &mut dyn Sink) {
        if let Err(why) = self.validate(d) {
            self.stats.corrupt += 1;
            sink.event(Event::Corrupt(why));
            // Treat it as lost: what it carried is gone.
            self.loss(sink);
            return;
        }
        self.stats.datagrams += 1;
        let seq = rd32(d, 4);
        if let Some(ls) = self.last_seq {
            let gap = seq.wrapping_sub(ls).wrapping_sub(1);
            if gap != 0 && gap < 1_000_000 {
                self.stats.lost += gap as u64;
                sink.event(Event::Lost(gap));
                self.loss(sink);
            }
        }
        let nw = rd32(d, 32);
        self.last_seq = Some(seq);
        self.next_index = Some(rd32(d, 28).wrapping_add(nw));
        let st = rd32(d, 24);
        sink.adc_status(rd32(d, 20), (st & 0x7ff) as u16, (st >> 16) as u16);

        let mut g = [0u32; 16];
        for k in 0..nw as usize / 16 {
            for (j, w) in g.iter_mut().enumerate() {
                *w = rd32(d, 36 + 4 * (16 * k + j));
            }
            let tag = (g[0] >> 28) as usize;
            let e = (g[0] >> 24) & 15;
            if tag as u32 == SNAP_TAG {
                self.snapshot_group(&g, e, sink);
                continue;
            }
            match e {
                15 => self.marker(tag, &g, sink),
                14 => self.sync(tag, &g, sink),
                _ => {
                    let dd = &mut self.ddc[tag];
                    if let Some(ep) = dd.epoch {
                        decode_group(&g, mantissa_index(ep.cfg.bits), &mut dd.stage);
                        dd.groups += 1;
                    }
                }
            }
        }
    }

    fn loss(&mut self, sink: &mut dyn Sink) {
        for dd in self.ddc.iter_mut() {
            if dd.epoch.is_some() && dd.loss_at.is_none() {
                dd.loss_at = Some(dd.stage.len());
            }
        }
        if self.snap.take().is_some() {
            self.stats.snapshots_incomplete += 1;
            sink.event(Event::SnapshotIncomplete);
        }
        // The word index restarts its check after a loss.
        self.next_index = None;
    }

    fn marker(&mut self, ddc: usize, g: &[u32], sink: &mut dyn Sink) {
        let (epoch, cfg, tick) = marker_fields(g);
        let Some(cfg) = DdcCfg::from_word(cfg) else { return };
        let dd = &mut self.ddc[ddc];
        // Whatever was staged in the old epoch is committed as it is.
        if let Some(ep) = dd.epoch
            && !dd.stage.is_empty()
        {
            sink.iq(&ep, dd.committed, &dd.stage);
        }
        dd.stage.clear();
        dd.loss_at = None;
        dd.groups = 0;
        dd.committed = 0;
        dd.epoch = if cfg.enable { Some(Epoch { ddc: ddc as u8, epoch, cfg, tick }) } else { None };
        sink.event(Event::Marker { ddc: ddc as u8 });
    }

    fn sync(&mut self, ddc: usize, g: &[u32], sink: &mut dyn Sink) {
        let dd = &mut self.ddc[ddc];
        let Some(ep) = dd.epoch else { return };
        let epoch = ((g[0] >> 16) & 0xff) as u8;
        let next = g[0] & 0xffff;
        if epoch != ep.epoch {
            dd.epoch = None;
            dd.stage.clear();
            dd.loss_at = None;
            self.stats.desyncs += 1;
            sink.event(Event::Desync { ddc: ddc as u8 });
            return;
        }
        let missing = next.wrapping_sub(dd.groups) & 0xffff;
        if missing != 0 {
            if missing >= 0x8000 {
                // More groups than the radio says it sent: the stream is out of step.
                dd.epoch = None;
                dd.stage.clear();
                dd.loss_at = None;
                self.stats.desyncs += 1;
                sink.event(Event::Desync { ddc: ddc as u8 });
                return;
            }
            let s = GROUP_SAMPLES[mantissa_index(ep.cfg.bits)];
            let at = dd.loss_at.unwrap_or(dd.stage.len());
            let zeros = std::iter::repeat_n(Complex32::new(0.0, 0.0), missing as usize * s);
            dd.stage.splice(at..at, zeros);
            dd.groups += missing;
            self.stats.groups_missing += missing as u64;
            sink.event(Event::GroupsMissing { ddc: ddc as u8, groups: missing });
        }
        if !dd.stage.is_empty() {
            sink.iq(&ep, dd.committed, &dd.stage);
            dd.committed += dd.stage.len() as u64;
            dd.stage.clear();
        }
        dd.loss_at = None;
    }

    fn snapshot_group(&mut self, g: &[u32], e: u32, sink: &mut dyn Sink) {
        if e == 3 {
            if self.snap.is_some() {
                self.stats.snapshots_incomplete += 1;
                sink.event(Event::SnapshotIncomplete);
            }
            let buf = self.spare.take().unwrap_or_else(|| Box::new([0i16; SNAP_SAMPLES]));
            let tick = (((g[1] & 0xffff) as u64) << 32) | g[2] as u64;
            self.snap = Some(SnapAsm { tick, next: 0, buf });
            return;
        }
        // A chunk: samples 30·idx .. 30·idx + 29, even sample in [31:16], odd in [15:0].
        let idx = (g[0] & 0xffff) as u16;
        let Some(s) = self.snap.as_mut() else { return };
        if idx != s.next {
            if let Some(s) = self.snap.take() {
                self.spare = Some(s.buf);
            }
            self.stats.snapshots_incomplete += 1;
            sink.event(Event::SnapshotIncomplete);
            return;
        }
        let base = 30 * idx as usize;
        for (j, &w) in g[1..].iter().enumerate() {
            for (h, v) in [(0, (w >> 16) as u16 as i16), (1, w as u16 as i16)] {
                let n = base + 2 * j + h;
                if n < SNAP_SAMPLES {
                    s.buf[n] = v;
                }
            }
        }
        s.next += 1;
        if s.next == SNAP_CHUNKS {
            let s = self.snap.take().unwrap();
            self.stats.snapshots += 1;
            sink.snapshot(Snapshot { tick: s.tick, samples: s.buf });
        }
    }

    /// Return a snapshot's buffer for reuse, so the steady state allocates nothing.
    pub fn recycle(&mut self, buf: Box<[i16; SNAP_SAMPLES]>) {
        self.spare = Some(buf);
    }
}

fn mantissa_index(bits: u8) -> usize {
    MANTISSA_BITS.iter().position(|&b| b == bits).unwrap_or(4)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Encode S pairs of (imag, real) M-bit fields into a group, as the gateware's packer does.
    pub(crate) fn encode_group(tag: u32, e: u32, code: usize, pairs: &[(i32, i32)]) -> [u32; 16] {
        let m = MANTISSA_BITS[code] as usize;
        let mut bits = vec![0u8; 512];
        for i in 0..4 {
            bits[i] = ((tag >> (3 - i)) & 1) as u8;
            bits[4 + i] = ((e >> (3 - i)) & 1) as u8;
        }
        let mut pos = 8;
        for &(im, re) in pairs {
            for v in [im, re] {
                for b in 0..m {
                    bits[pos] = ((v >> (m - 1 - b)) & 1) as u8;
                    pos += 1;
                }
            }
        }
        let mut g = [0u32; 16];
        for (i, b) in bits.iter().enumerate() {
            g[i / 32] |= (*b as u32) << (31 - i % 32);
        }
        g
    }

    #[test]
    fn group_decode_all_widths() {
        for code in 0..5 {
            let m = MANTISSA_BITS[code] as i32;
            let s = GROUP_SAMPLES[code];
            let lim = 1 << (m - 1);
            let pairs: Vec<(i32, i32)> =
                (0..s as i32).map(|k| ((k * 37) % (2 * lim) - lim, lim - 1 - (k * 53) % (2 * lim))).collect();
            let e = (16 - m) as u32;
            let g = encode_group(3, e, code, &pairs);
            let mut out = Vec::new();
            decode_group(&g, code, &mut out);
            assert_eq!(out.len(), s);
            for (x, &(im, re)) in out.iter().zip(&pairs) {
                assert_eq!(x.re, (re << e) as f32 / 32768.0, "code {code}");
                assert_eq!(x.im, (im << e) as f32 / 32768.0, "code {code}");
            }
        }
    }

    struct Collect {
        iq: Vec<(u8, u64, usize)>,
        samples: Vec<Complex32>,
        snaps: usize,
        events: Vec<Event>,
    }

    impl Sink for Collect {
        fn iq(&mut self, ep: &Epoch, first: u64, data: &[Complex32]) {
            self.iq.push((ep.ddc, first, data.len()));
            self.samples.extend_from_slice(data);
        }
        fn snapshot(&mut self, _s: Snapshot) {
            self.snaps += 1;
        }
        fn adc_status(&mut self, _w: u32, _p: u16, _c: u16) {}
        fn event(&mut self, ev: Event) {
            self.events.push(ev);
        }
    }

    fn datagram(seq: u32, index: u32, groups: &[[u32; 16]]) -> Vec<u8> {
        let nw = 16 * groups.len();
        let mut d = Vec::new();
        d.extend_from_slice(b"KOD1");
        d.extend_from_slice(&seq.to_le_bytes());
        d.extend_from_slice(&0u16.to_le_bytes());
        d.extend_from_slice(&((KOW2_HDR + 4 * nw) as u16).to_le_bytes());
        d.extend_from_slice(b"KOW2");
        for w in [seq, 0, 0, index, nw as u32] {
            d.extend_from_slice(&w.to_le_bytes());
        }
        for g in groups {
            for w in g {
                d.extend_from_slice(&w.to_le_bytes());
            }
        }
        d
    }

    fn marker(ddc: u32, epoch: u32, cfg: u32, tick: u64) -> [u32; 16] {
        let mut g = [0u32; 16];
        g[0] = (ddc << 28) | (15 << 24) | (epoch << 16) | ((cfg >> 8) & 0xffff);
        g[1] = ((cfg & 0xff) << 24) | (((cfg >> 24) & 1) << 16) | ((tick >> 32) as u32 & 0xffff);
        g[2] = tick as u32;
        g
    }

    fn sync(ddc: u32, epoch: u32, next: u32) -> [u32; 16] {
        let mut g = [0u32; 16];
        g[0] = (ddc << 28) | (14 << 24) | (epoch << 16) | (next & 0xffff);
        g
    }

    #[test]
    fn loss_is_filled_with_zeros_at_the_right_place() {
        let cfg = DdcCfg { r2: 1, bits: 16, enable: true };
        let data = |k: i32| encode_group(2, 0, 4, &[(k, k); 15]);
        let mut dec = Decoder::new();
        let mut c = Collect { iq: vec![], samples: vec![], snaps: 0, events: vec![] };
        let d0 = datagram(1, 0, &[marker(2, 7, cfg.word(), 1234), data(1), data(2)]);
        dec.datagram(&d0, &mut c);
        assert_eq!(dec.epoch(2).unwrap().tick, 1234);
        // Datagram 2 (two groups) is lost.
        let d3 = datagram(3, 96, &[data(5), sync(2, 7, 5)]);
        dec.datagram(&d3, &mut c);
        assert_eq!(c.iq, vec![(2, 0, 5 * 15)]);
        assert!(c.events.contains(&Event::Lost(1)));
        assert!(c.events.contains(&Event::GroupsMissing { ddc: 2, groups: 2 }));
        let v: Vec<f32> = c.samples.iter().step_by(15).map(|x| x.re * 32768.0).collect();
        assert_eq!(v, vec![1.0, 2.0, 0.0, 0.0, 5.0]);
    }

    #[test]
    fn corrupt_datagrams_are_dropped() {
        let cfg = DdcCfg { r2: 1, bits: 16, enable: true };
        let mut dec = Decoder::new();
        let mut c = Collect { iq: vec![], samples: vec![], snaps: 0, events: vec![] };
        let mut d = datagram(1, 0, &[marker(0, 1, cfg.word(), 0), encode_group(0, 0, 4, &[(1, 1); 15])]);
        // An exponent above 0 is impossible for a 16-bit mantissa.
        let n = d.len();
        d[n - 64 + 3] |= 0x01;
        dec.datagram(&d, &mut c);
        assert_eq!(dec.stats.corrupt, 1);
        assert!(dec.epoch(0).is_none());
    }

    #[test]
    fn snapshot_assembly() {
        let mut dec = Decoder::new();
        let mut c = Collect { iq: vec![], samples: vec![], snaps: 0, events: vec![] };
        let mut groups = Vec::new();
        let mut h = [0u32; 16];
        h[0] = (15 << 28) | (3 << 24);
        h[1] = 0x12;
        h[2] = 0x3456_7890;
        h[3] = SNAP_SAMPLES as u32;
        groups.push(h);
        for idx in 0..SNAP_CHUNKS as u32 {
            let mut g = [0u32; 16];
            g[0] = (15 << 28) | (1 << 24) | idx;
            for j in 0..15 {
                let n = 30 * idx as usize + 2 * j;
                let a = if n < SNAP_SAMPLES { (n % 4096) as i32 - 2048 } else { 0 };
                let b = if n + 1 < SNAP_SAMPLES { ((n + 1) % 4096) as i32 - 2048 } else { 0 };
                g[1 + j] = ((a as u16 as u32) << 16) | b as u16 as u32;
            }
            groups.push(g);
        }
        let mut idx = 0;
        for (seq, chunk) in groups.chunks(20).enumerate() {
            dec.datagram(&datagram(seq as u32, idx, chunk), &mut c);
            idx += 16 * chunk.len() as u32;
        }
        assert_eq!(dec.stats.corrupt, 0, "{:?}", c.events);
        assert_eq!(c.snaps, 1);
    }
}
