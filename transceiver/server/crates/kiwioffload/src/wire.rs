//! The bytes on the wire: kbridge's control records (TCP 9073) and the frames of its data stream. Layouts follow
//! `bridge/kbridge.c` (`ko_req_t`, `ko_label_t`, `ko_wb2_cfg_t`, `ko_slice_msg_t`, `ko_wb_frame_t`,
//! `ko_lane_frame_t`) and `bridge/kwf.c` (`ko_wf_hdr_t`). Everything is little-endian and packed.

/// A UDP datagram of the data stream.
pub const KOD1: u32 = 0x3144_4F4B;
/// The configuration preamble, sent once per connection right after the hello.
pub const KOC2: u32 = 0x3243_4F4B;
/// A slice message: what a DDC now carries, or why a request was refused.
pub const KOS1: u32 = 0x3153_4F4B;
/// A full-band waterfall row.
pub const KWF1: u32 = 0x3146_574B;
/// SPI words.
pub const KOW2: u32 = 0x3257_4F4B;
/// A PRU lanes record.
pub const KOL2: u32 = 0x324C_4F4B;
/// The ADC tick to UTC map (only once asked for: op 9).
pub const KOT1: u32 = 0x3154_4F4B;
/// A request (host to kbridge).
pub const KOQ1: u32 = 0x3151_4F4B;
/// A label (host to kbridge).
pub const KOL1: u32 = 0x314C_4F4B;
/// kbridge's description of itself in answer to op 10: {magic, length} then the JSON.
pub const KOJ1: u32 = 0x314A_4F4B;

/// The hello for a probe: one line of JSON comes back, then kbridge closes. Nothing is attached.
pub const HELLO_INFO: &[u8] = b"KIWI-OFFLOAD-INF\n";
/// The hello for a host with its data on this TCP connection.
pub const HELLO_TCP: &[u8] = b"KIWI-OFFLOAD-WB2\n";
/// The hello for a host with its data as UDP datagrams (the TCP connection then carries control only).
pub const HELLO_WBU: &[u8] = b"KIWI-OFFLOAD-WBU\n";
/// The UDP hello: kbridge sends the data to wherever the newest one came from.
pub const HELLO_UDP: &[u8] = b"KIWI-OFFLOAD-UDP";
/// kbridge's host port (TCP for control, and UDP for the data and its hellos).
pub const DEFAULT_PORT: u16 = 9073;
/// kweb's (and kiwid's) web port.
pub const WEB_PORT: u16 = 8073;
/// The KiwiSDR's ADC clock as kbridge assumes it for tuning and decimation (the real one is measured: `Info::adc_hz`
/// and `TimeMap::adc_hz`).
pub const ADC_NOMINAL_HZ: f64 = 66_666_600.0;
/// The slice id time and info requests use (a host id: replies to ids 256 and up go to kweb, not to the host).
pub const CONTROL_SLICE: u32 = 255;
/// The highest host slice id kbridge takes for a receiver (`max_slice`).
pub const MAX_SLICE: u32 = 14;

pub(crate) fn le32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}
pub(crate) fn le16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
pub(crate) fn le64(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}
pub(crate) fn lef64(b: &[u8], o: usize) -> f64 {
    f64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}
pub(crate) fn lef32(b: &[u8], o: usize) -> f32 {
    f32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

/// What a request asks for (`ko_req_t.op`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Op {
    /// Create a slice or change one (a width of 0 retunes and keeps its rate).
    Set = 1,
    /// Delete a slice.
    Delete = 2,
    /// The raw snapshots' period for the whole box (width_hz = ms, 0 off; route 2 = the lanes). This changes the
    /// full-band waterfall every user of the box sees.
    SnapshotPeriod = 3,
    /// Send the next waterfall row in full (after a lost delta).
    FullWaterfallRow = 4,
    /// The raw ADC snapshots to this host too (width_hz 1 on, 0 off; off at every attach).
    RawSnapshots = 5,
    /// Time frames (`KOT1`) on or off.
    Time = 9,
    /// What kbridge is: a `KOJ1` record on the control connection.
    Info = 10,
}

/// Which link a slice's samples take. `Auto` lets kbridge pick (the emptier one).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Route {
    #[default]
    Auto = 0,
    Spi = 1,
    Lanes = 2,
}

/// A `KOQ1` request's size: six u32 and two f64 (kbridge's packed `ko_req_t`; a wrong size misaligns every request
/// after it).
pub const KOQ1_LEN: usize = 40;

/// A `KOQ1` request.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Request {
    pub slice: u32,
    pub op: Op,
    /// The DDC's output gain step, 0..=8 (+6 dB each), or `None` to keep kbridge's (4 for a new slice).
    pub gain: Option<u8>,
    pub route: Route,
    /// Mantissa bits 8, 10, 12, 14 or 16, or `None` to keep (12 for a new slice).
    pub bits: Option<u8>,
    pub center_hz: f64,
    /// The usable width wanted; kbridge picks the decimation R so it lies in the slice's flat 80 %.
    pub width_hz: f64,
}

impl Request {
    pub fn set(slice: u32, center_hz: f64, width_hz: f64, gain: Option<u8>, bits: Option<u8>, route: Route) -> Self {
        Request { slice, op: Op::Set, gain, route, bits, center_hz, width_hz }
    }
    /// A new centre for a slice, its rate kept (width 0).
    pub fn retune(slice: u32, center_hz: f64) -> Self {
        Request { slice, op: Op::Set, gain: None, route: Route::Auto, bits: None, center_hz, width_hz: 0.0 }
    }
    pub fn delete(slice: u32) -> Self {
        Request { slice, op: Op::Delete, gain: None, route: Route::Auto, bits: None, center_hz: 0.0, width_hz: 0.0 }
    }
    /// Time frames on or off. center_hz -1 makes a kbridge without them refuse it ("centre outside ...") instead of
    /// making a slice.
    pub fn time(on: bool) -> Self {
        Request {
            slice: CONTROL_SLICE,
            op: Op::Time,
            gain: None,
            route: Route::Auto,
            bits: None,
            center_hz: -1.0,
            width_hz: if on { 1.0 } else { 0.0 },
        }
    }
    /// What the kbridge is: a `KOJ1` record comes back on the control connection.
    pub fn info() -> Self {
        Request {
            slice: CONTROL_SLICE,
            op: Op::Info,
            gain: None,
            route: Route::Auto,
            bits: None,
            center_hz: -1.0,
            width_hz: 0.0,
        }
    }
    /// The raw ADC snapshots forwarded to this host (they come as tag-15 groups in the SPI words).
    pub fn raw_snapshots(on: bool) -> Self {
        Request {
            slice: 0,
            op: Op::RawSnapshots,
            gain: None,
            route: Route::Auto,
            bits: None,
            center_hz: 0.0,
            width_hz: if on { 1.0 } else { 0.0 },
        }
    }
    /// The next waterfall row in full.
    pub fn full_row() -> Self {
        Request {
            slice: 0,
            op: Op::FullWaterfallRow,
            gain: None,
            route: Route::Auto,
            bits: None,
            center_hz: 0.0,
            width_hz: 0.0,
        }
    }
    /// The box's raw snapshot period (`None`: off), on the lanes or SPI.
    pub fn snapshot_period(ms: Option<f64>, lanes: bool) -> Self {
        Request {
            slice: 0,
            op: Op::SnapshotPeriod,
            gain: None,
            route: if lanes { Route::Lanes } else { Route::Auto },
            bits: None,
            center_hz: 0.0,
            width_hz: ms.unwrap_or(0.0),
        }
    }
    pub fn to_bytes(&self) -> [u8; KOQ1_LEN] {
        let mut b = [0u8; KOQ1_LEN];
        b[0..4].copy_from_slice(&KOQ1.to_le_bytes());
        b[4..8].copy_from_slice(&self.slice.to_le_bytes());
        b[8..12].copy_from_slice(&(self.op as u32).to_le_bytes());
        b[12..16].copy_from_slice(&self.gain.map_or(0xff, u32::from).to_le_bytes());
        b[16..20].copy_from_slice(&(self.route as u32).to_le_bytes());
        b[20..24].copy_from_slice(&self.bits.map_or(0, u32::from).to_le_bytes());
        b[24..32].copy_from_slice(&self.center_hz.to_le_bytes());
        b[32..40].copy_from_slice(&self.width_hz.to_le_bytes());
        b
    }
}

/// A `KOL1` label's size.
pub const KOL1_LEN: usize = 80;

/// A `KOL1` label, shown on kweb's admin page: for a host slice, or (`None`) the host itself. kbridge keeps 71
/// bytes and a NUL; the text is cut at a character boundary so what it shows is still UTF-8.
pub fn label_bytes(slice: Option<u32>, text: &str) -> [u8; KOL1_LEN] {
    let mut b = [0u8; KOL1_LEN];
    b[0..4].copy_from_slice(&KOL1.to_le_bytes());
    b[4..8].copy_from_slice(&slice.unwrap_or(0xffff_ffff).to_le_bytes());
    let mut n = text.len().min(71);
    while !text.is_char_boundary(n) {
        n -= 1;
    }
    b[8..8 + n].copy_from_slice(&text.as_bytes()[..n]);
    b
}

/// The `KOC2` preamble's size.
pub const KOC2_LEN: usize = 264;

/// The `KOC2` preamble kbridge sends once per connection: its standing (`[host]` config) slices. Their slice ids are
/// 0..nch in some order; they are applied while a host is attached and come with a `KOS1` "current" each.
#[derive(Clone, Debug, PartialEq)]
pub struct KiwiConfig {
    /// Standing slices.
    pub nch: u32,
    /// Block-floating-point packed words (`WB_PACK`): runtime slices need it.
    pub packed: bool,
    pub decim: [u32; 16],
    pub gain: [u32; 16],
    pub freq_hz: [f64; 16],
}

impl KiwiConfig {
    pub fn parse(b: &[u8]) -> Option<Self> {
        if b.len() < KOC2_LEN || le32(b, 0) != KOC2 {
            return None;
        }
        let nch = le32(b, 4);
        let mut c = KiwiConfig {
            nch: nch & 0xffff,
            packed: (nch >> 16) & 1 != 0,
            decim: [0; 16],
            gain: [0; 16],
            freq_hz: [0.0; 16],
        };
        for i in 0..16 {
            c.decim[i] = le32(b, 8 + 4 * i);
            c.gain[i] = le32(b, 72 + 4 * i);
            c.freq_hz[i] = lef64(b, 136 + 8 * i);
        }
        Some(c)
    }
}

/// A slice message's status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliceStatus {
    /// The DDC carries the slice from its marker with this epoch on.
    Active,
    /// Deleted (or moved away from this DDC).
    Deleted,
    /// The request was refused: the message says why; nothing changed.
    Refused,
    /// Taken away (kweb's slices only).
    Preempted,
    Other(u32),
}

/// A `KOS1` message's size.
pub const KOS1_LEN: usize = 116;

/// A `KOS1` slice message.
#[derive(Clone, Debug, PartialEq)]
pub struct SliceMsg {
    pub slice: u32,
    /// The DDC, or `None` (an acknowledgement or a refusal).
    pub ddc: Option<u8>,
    /// The DDC's change number: its marker group's epoch is this modulo 256.
    pub rel: u32,
    pub status: SliceStatus,
    pub r: u32,
    pub gain: u32,
    pub lanes: bool,
    pub bits: u32,
    pub freq_hz: f64,
    /// The rate from the nominal ADC clock (the true one is `TimeMap::adc_hz / 2R`).
    pub fs: f64,
    /// "created", "changed", "moved", "moved away", "deleted", "current" (a slice from before we attached),
    /// "time frames on", or the reason for a refusal ("over budget: 80.1 + 24.4 > 84 Mbit/s", "no narrow-capable DDC
    /// (0..3) free", "too wide: ...", "link full: ...", "no DDC free", "centre outside ...").
    pub msg: String,
}

impl SliceMsg {
    pub fn parse(b: &[u8]) -> Option<SliceMsg> {
        if b.len() < KOS1_LEN || le32(b, 0) != KOS1 {
            return None;
        }
        let ddc = le32(b, 8);
        let status = match le32(b, 16) {
            0 => SliceStatus::Active,
            1 => SliceStatus::Deleted,
            2 => SliceStatus::Refused,
            3 => SliceStatus::Preempted,
            x => SliceStatus::Other(x),
        };
        let m = &b[52..116];
        let end = m.iter().position(|&c| c == 0).unwrap_or(m.len());
        Some(SliceMsg {
            slice: le32(b, 4),
            ddc: if ddc < 16 { Some(ddc as u8) } else { None },
            rel: le32(b, 12),
            status,
            r: le32(b, 20),
            gain: le32(b, 24),
            lanes: le32(b, 28) != 0,
            bits: le32(b, 32),
            freq_hz: lef64(b, 36),
            fs: lef64(b, 44),
            msg: String::from_utf8_lossy(&m[..end]).into_owned(),
        })
    }
}

/// A `KWF1` row header (28 bytes; `ko_wf_hdr_t`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WfHeader {
    /// Row number in this host session.
    pub seq: u32,
    /// The FPGA's snapshot id (8 bits, wrapping).
    pub snap_id: u32,
    /// Bit 0: a full row (else a delta); bit 1: snapshots were dropped before this row (kbridge's FFT was busy).
    pub flags: u16,
    pub nbins: u16,
    /// Code 0 is db0_x10 / 10 dBFS (-1400: -140 dBFS).
    pub db0_x10: i16,
    /// dB per code times 100 (50: 0.5 dB).
    pub step_x100: u16,
    /// A delta's base: the row it applies on (seq - 1).
    pub base_seq: u32,
    /// Payload bytes: full = nbins codes; delta = nbins / 8 mask bytes and one code per set bit.
    pub nbytes: u32,
}

pub const KWF1_HDR_LEN: usize = 28;

impl WfHeader {
    pub fn parse(b: &[u8]) -> Option<WfHeader> {
        if b.len() < KWF1_HDR_LEN || le32(b, 0) != KWF1 {
            return None;
        }
        Some(WfHeader {
            seq: le32(b, 4),
            snap_id: le32(b, 8),
            flags: le16(b, 12),
            nbins: le16(b, 14),
            db0_x10: le16(b, 16) as i16,
            step_x100: le16(b, 18),
            base_seq: le32(b, 20),
            nbytes: le32(b, 24),
        })
    }
    pub fn full(&self) -> bool {
        self.flags & 1 != 0
    }
    /// A code's level in dBFS (relative to the ADC's full scale).
    pub fn dbfs(&self, code: u8) -> f32 {
        self.db0_x10 as f32 / 10.0 + code as f32 * self.step_x100 as f32 / 100.0
    }
}

/// Mantissa bits to samples per 16-word group (gateware `WB_PACK`).
pub fn samples_per_group(bits: u8) -> usize {
    match bits {
        16 => 15,
        14 => 18,
        10 => 25,
        8 => 31,
        _ => 21,
    }
}

/// The cfg word's bits code (`cfg[21:19]`) to mantissa bits (kbridge's `bits_code`, inverted).
pub fn bits_of_code(code: u32) -> u8 {
    match code {
        1 => 10,
        2 => 8,
        3 => 14,
        4 => 16,
        _ => 12,
    }
}

/// Link bits per complex sample at a mantissa width: a group is 512 bits for its samples (12 bits: 512 / 21 =
/// 24.38; 8: 16.52; 10: 20.48; 14: 28.44; 16: 34.13).
pub fn bits_per_sample(bits: u8) -> f64 {
    512.0 / samples_per_group(bits) as f64
}

/// Whether kbridge takes this mantissa width (anything else keeps the slice's, or 12).
pub fn valid_bits(bits: u8) -> bool {
    matches!(bits, 8 | 10 | 12 | 14 | 16)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn requests_bin() -> Vec<u8> {
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/requests.bin")).unwrap()
    }

    /// The requests and labels byte for byte as the C clients build them (the generator's `ko_req_t`, `ko_label_t`).
    #[test]
    fn requests_match_kbridges_structs() {
        let want = requests_bin();
        let mut got = Vec::new();
        let reqs = [
            Request::set(3, 909_000.0, 104_000.0, None, Some(12), Route::Auto),
            Request::set(3, 7_074_000.0, 0.0, Some(4), Some(14), Route::Lanes),
            Request::delete(3),
            Request::time(true),
            Request::time(false),
            Request::info(),
            Request::raw_snapshots(true),
            Request::full_row(),
            Request::snapshot_period(Some(100.0), true),
        ];
        for r in reqs {
            got.extend_from_slice(&r.to_bytes());
        }
        got.extend_from_slice(&label_bytes(None, "hl2trx test"));
        got.extend_from_slice(&label_bytes(
            Some(3),
            "a label of more than seventy-one characters is cut by the client so it ends with a NUL",
        ));
        assert_eq!(got.len(), want.len());
        for (i, (a, b)) in got.chunks(8).zip(want.chunks(8)).enumerate() {
            assert_eq!(a, b, "bytes {}..", i * 8);
        }
    }

    #[test]
    fn retune_keeps_the_rate() {
        let b = Request::retune(4, 7_100_000.0).to_bytes();
        assert_eq!((le32(&b, 4), le32(&b, 8), le32(&b, 12), le32(&b, 20)), (4, 1, 0xff, 0));
        assert_eq!(lef64(&b, 32), 0.0);
    }

    #[test]
    fn labels_cut_on_a_character() {
        let s = "é".repeat(40); // 80 bytes: 71 would split the 36th
        let b = label_bytes(Some(1), &s);
        let text = &b[8..];
        let end = text.iter().position(|&c| c == 0).unwrap();
        assert_eq!(end, 70);
        assert!(std::str::from_utf8(&text[..end]).is_ok());
        assert_eq!(le32(&b, 4), 1);
    }

    #[test]
    fn the_preamble() {
        let b = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/koc2.bin")).unwrap();
        let c = KiwiConfig::parse(&b).unwrap();
        assert_eq!((c.nch, c.packed, c.decim[0], c.gain[0], c.freq_hz[0]), (1, true, 87, 2, 7_100_000.0));
        assert_eq!(c.decim[1], 0);
        assert!(KiwiConfig::parse(&b[..263]).is_none());
        let mut bad = b.clone();
        bad[0] = 0;
        assert!(KiwiConfig::parse(&bad).is_none());
    }

    #[test]
    fn group_sizes() {
        for (bits, s, bps) in [(8, 31, 16.52), (10, 25, 20.48), (12, 21, 24.38), (14, 18, 28.44), (16, 15, 34.13)] {
            assert_eq!(samples_per_group(bits), s);
            assert!((bits_per_sample(bits) - bps).abs() < 0.005, "{bits}");
            assert!(valid_bits(bits));
        }
        assert!(!valid_bits(11));
        for code in 0..5 {
            let b = bits_of_code(code);
            let back = match b {
                10 => 1,
                8 => 2,
                14 => 3,
                16 => 4,
                _ => 0,
            };
            assert_eq!(back, code);
        }
    }
}
