//! The mode table (SSTV Next's modes.c). Every line is a list of segments, so the encoder and the decoder need no
//! mode-specific code. Two-row modes (PD, Robot 36) are one "line" carrying two picture rows; their colour difference
//! scans are shared by both rows.

pub const F_SYNC: f64 = 1200.0;
pub const F_BLACK: f64 = 1500.0;
pub const F_WHITE: f64 = 2300.0;
pub const F_LEADER: f64 = 1900.0;

/// MMSSTV's narrow modes (MP73-N ... MC180-N): 1900 Hz sync, video 2044..2300 Hz, the whole signal in about 500 Hz.
pub const N_SYNC: f64 = 1900.0;
pub const N_BLACK: f64 = 2044.0;
pub const N_WHITE: f64 = 2300.0;
/// A narrow mode's `vis`: this | its MMSSTV mode byte (sent in an FSK header, not a VIS).
pub const NARROW_VIS: i32 = 0x100;

/// `Mode::flags`: narrow frequencies and the FSK header.
pub const NARROW: u32 = 1;
/// YCrCb with BT.601 studio range (MMSSTV's MP and MN modes).
pub const YCC601: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegType {
    Tone,
    Sync,
    Scan,
}

/// A scan's channel: R, G, B (RGB modes), or Y, Cr, Cb (YCrCb modes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ch {
    R = 0,
    G = 1,
    B = 2,
    Y = 3,
    Cr = 4,
    Cb = 5,
}

/// One segment of a line: a fixed tone, the sync pulse, or a scan.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seg {
    pub kind: SegType,
    pub ms: f64,
    /// Tone and sync.
    pub freq: f64,
    /// Scan.
    pub ch: Ch,
    /// Scan: which picture row of the line (Y in PD).
    pub row: usize,
}

#[derive(Debug, PartialEq)]
pub struct Mode {
    pub name: &'static str,
    pub id: &'static str,
    pub vis: i32,
    pub width: usize,
    pub height: usize,
    /// Picture rows a line carries (PD: 2).
    pub rows: usize,
    /// An extra sync pulse before line 0 (Scottie).
    pub pre_sync_ms: f64,
    pub seg: &'static [Seg],
    pub flags: u32,
}

const fn tone(ms: f64, f: f64) -> Seg {
    Seg { kind: SegType::Tone, ms, freq: f, ch: Ch::R, row: 0 }
}
const fn sync(ms: f64) -> Seg {
    Seg { kind: SegType::Sync, ms, freq: F_SYNC, ch: Ch::R, row: 0 }
}
const fn nsync(ms: f64) -> Seg {
    Seg { kind: SegType::Sync, ms, freq: N_SYNC, ch: Ch::R, row: 0 }
}
const fn scan(c: Ch, ms: f64) -> Seg {
    Seg { kind: SegType::Scan, ms, freq: 0.0, ch: c, row: 0 }
}
const fn scanr(c: Ch, ms: f64, row: usize) -> Seg {
    Seg { kind: SegType::Scan, ms, freq: 0.0, ch: c, row }
}

/// Scottie: sep, G, sep, B, sync, porch, R (and one more sync before line 0).
macro_rules! scottie {
    ($t:expr) => {
        &[
            tone(1.5, 1500.0),
            scan(Ch::G, $t),
            tone(1.5, 1500.0),
            scan(Ch::B, $t),
            sync(9.0),
            tone(1.5, 1500.0),
            scan(Ch::R, $t),
        ]
    };
}
/// Martin: sync, porch, G, sep, B, sep, R, sep.
macro_rules! martin {
    ($t:expr) => {
        &[
            sync(4.862),
            tone(0.572, 1500.0),
            scan(Ch::G, $t),
            tone(0.572, 1500.0),
            scan(Ch::B, $t),
            tone(0.572, 1500.0),
            scan(Ch::R, $t),
            tone(0.572, 1500.0),
        ]
    };
}
/// Wraase SC2: sync, porch, R, G, B.
macro_rules! wraase {
    ($t:expr) => {
        &[sync(5.5225), tone(0.5, 1500.0), scan(Ch::R, $t), scan(Ch::G, $t), scan(Ch::B, $t)]
    };
}
/// Pasokon: sync, porch, R, porch, G, porch, B, porch.
macro_rules! pasokon {
    ($s:expr, $p:expr, $t:expr) => {
        &[
            sync($s),
            tone($p, 1500.0),
            scan(Ch::R, $t),
            tone($p, 1500.0),
            scan(Ch::G, $t),
            tone($p, 1500.0),
            scan(Ch::B, $t),
            tone($p, 1500.0),
        ]
    };
}
/// PD: sync, porch, Y (row 0), R-Y, B-Y, Y (row 1).
macro_rules! pd {
    ($t:expr) => {
        &[sync(20.0), tone(2.080, 1500.0), scanr(Ch::Y, $t, 0), scan(Ch::Cr, $t), scan(Ch::Cb, $t), scanr(Ch::Y, $t, 1)]
    };
}
/// Robot B/W: sync, porch, luminance.
macro_rules! robotbw {
    ($t:expr) => {
        &[sync(6.0), tone(2.0, 1500.0), scan(Ch::Y, $t)]
    };
}
/// MMSSTV MP-N: sync 9 ms, porch 1 ms, Y (row 0), R-Y, B-Y, Y (row 1).
macro_rules! mpn {
    ($t:expr) => {
        &[nsync(9.0), tone(1.0, N_BLACK), scanr(Ch::Y, $t, 0), scan(Ch::Cr, $t), scan(Ch::Cb, $t), scanr(Ch::Y, $t, 1)]
    };
}
/// MMSSTV MC-N: sync 8 ms, porch 0.5 ms, R, G, B.
macro_rules! mcn {
    ($t:expr) => {
        &[nsync(8.0), tone(0.5, N_BLACK), scan(Ch::R, $t), scan(Ch::G, $t), scan(Ch::B, $t)]
    };
}

/// Robot 72: sync, porch, Y, sep 1500 + porch 1900, R-Y, sep 2300 + porch 1900, B-Y.
const ROBOT72: &[Seg] = &[
    sync(9.0),
    tone(3.0, 1500.0),
    scan(Ch::Y, 138.0),
    tone(4.5, 1500.0),
    tone(1.5, 1900.0),
    scan(Ch::Cr, 69.0),
    tone(4.5, 2300.0),
    tone(1.5, 1900.0),
    scan(Ch::Cb, 69.0),
];
/// Robot 36: two 150 ms lines; the even one carries R-Y (separator 1500 Hz), the odd one B-Y (2300 Hz).
const ROBOT36: &[Seg] = &[
    sync(9.0),
    tone(3.0, 1500.0),
    scanr(Ch::Y, 88.0, 0),
    tone(4.5, 1500.0),
    tone(1.5, 1900.0),
    scan(Ch::Cr, 44.0),
    sync(9.0),
    tone(3.0, 1500.0),
    scanr(Ch::Y, 88.0, 1),
    tone(4.5, 2300.0),
    tone(1.5, 1900.0),
    scan(Ch::Cb, 44.0),
];
const FAX480: &[Seg] = &[sync(5.12), scan(Ch::Y, 262.144)];

const fn m(
    name: &'static str,
    id: &'static str,
    vis: i32,
    width: usize,
    height: usize,
    rows: usize,
    pre_sync_ms: f64,
    seg: &'static [Seg],
    flags: u32,
) -> Mode {
    Mode { name, id, vis, width, height, rows, pre_sync_ms, seg, flags }
}
const fn nvis(d: i32) -> i32 {
    NARROW_VIS | d
}

pub static MODES: [Mode; 35] = [
    m("Robot 36", "r36", 8, 320, 240, 2, 0.0, ROBOT36, 0),
    m("Robot 72", "r72", 12, 320, 240, 1, 0.0, ROBOT72, 0),
    m("Scottie S1", "s1", 60, 320, 256, 1, 9.0, scottie!(138.240), 0),
    m("Scottie S2", "s2", 56, 320, 256, 1, 9.0, scottie!(88.064), 0),
    m("Scottie S3", "s3", 52, 320, 128, 1, 9.0, scottie!(138.240), 0),
    m("Scottie S4", "s4", 48, 320, 128, 1, 9.0, scottie!(88.064), 0),
    m("Scottie DX", "sdx", 76, 320, 256, 1, 9.0, scottie!(345.600), 0),
    m("Martin M1", "m1", 44, 320, 256, 1, 0.0, martin!(146.432), 0),
    m("Martin M2", "m2", 40, 320, 256, 1, 0.0, martin!(73.216), 0),
    m("Martin M3", "m3", 36, 320, 128, 1, 0.0, martin!(146.432), 0),
    m("Martin M4", "m4", 32, 320, 128, 1, 0.0, martin!(73.216), 0),
    m("PD50", "pd50", 93, 320, 256, 2, 0.0, pd!(91.520), 0),
    m("PD90", "pd90", 99, 320, 256, 2, 0.0, pd!(170.240), 0),
    m("PD120", "pd120", 95, 640, 496, 2, 0.0, pd!(121.600), 0),
    m("PD160", "pd160", 98, 512, 400, 2, 0.0, pd!(195.584), 0),
    m("PD180", "pd180", 96, 640, 496, 2, 0.0, pd!(183.040), 0),
    m("PD240", "pd240", 97, 640, 496, 2, 0.0, pd!(244.480), 0),
    m("PD290", "pd290", 94, 800, 616, 2, 0.0, pd!(228.800), 0),
    m("Wraase SC2-60", "sc60", 59, 320, 256, 1, 0.0, wraase!(78.1207), 0),
    m("Wraase SC2-120", "sc120", 63, 320, 256, 1, 0.0, wraase!(156.5025), 0),
    m("Wraase SC2-180", "sc180", 55, 320, 256, 1, 0.0, wraase!(235.000), 0),
    m("Pasokon P3", "p3", 113, 640, 496, 1, 0.0, pasokon!(5.208, 1.042, 133.333), 0),
    m("Pasokon P5", "p5", 114, 640, 496, 1, 0.0, pasokon!(7.813, 1.563, 200.000), 0),
    m("Pasokon P7", "p7", 115, 640, 496, 1, 0.0, pasokon!(10.417, 2.083, 266.667), 0),
    m("Robot 8 B/W", "bw8", 2, 160, 120, 1, 0.0, robotbw!(58.89709), 0),
    m("Robot 12 B/W", "bw12", 6, 160, 120, 1, 0.0, robotbw!(92.0), 0),
    m("Robot 24 B/W", "bw24", 10, 320, 240, 1, 0.0, robotbw!(92.0), 0),
    m("Robot 36 B/W", "bw36", 14, 320, 240, 1, 0.0, robotbw!(142.0), 0),
    m("FAX480", "fax480", 85, 512, 480, 1, 0.0, FAX480, 0),
    m("MP73-N", "mp73n", nvis(0x02), 320, 256, 2, 0.0, mpn!(140.0), NARROW | YCC601),
    m("MP110-N", "mp110n", nvis(0x04), 320, 256, 2, 0.0, mpn!(212.0), NARROW | YCC601),
    m("MP140-N", "mp140n", nvis(0x05), 320, 256, 2, 0.0, mpn!(270.0), NARROW | YCC601),
    m("MC110-N", "mc110n", nvis(0x14), 320, 256, 1, 0.0, mcn!(140.0), NARROW),
    m("MC140-N", "mc140n", nvis(0x15), 320, 256, 1, 0.0, mcn!(180.0), NARROW),
    m("MC180-N", "mc180n", nvis(0x16), 320, 256, 1, 0.0, mcn!(232.0), NARROW),
];

pub fn count() -> usize {
    MODES.len()
}

pub fn at(i: usize) -> Option<&'static Mode> {
    MODES.get(i)
}

pub fn by_vis(vis: i32) -> Option<&'static Mode> {
    MODES.iter().find(|m| m.vis == vis)
}

pub fn by_id(id: &str) -> Option<&'static Mode> {
    MODES.iter().find(|m| m.id == id)
}

/// A mode's index in the table.
pub fn index(m: &Mode) -> usize {
    MODES.iter().position(|x| std::ptr::eq(x, m)).unwrap_or(0)
}

impl Mode {
    pub fn line_ms(&self) -> f64 {
        let mut t = 0.0;
        for s in self.seg {
            t += s.ms;
        }
        t
    }

    /// Where segment `idx` starts, from the line's start.
    pub fn seg_start_ms(&self, idx: usize) -> f64 {
        let mut t = 0.0;
        for s in &self.seg[..idx] {
            t += s.ms;
        }
        t
    }

    /// The first sync segment.
    pub fn sync_seg(&self) -> usize {
        self.seg.iter().position(|s| s.kind == SegType::Sync).unwrap_or(0)
    }

    /// Sync pulses a line (Robot 36: 2).
    pub fn sync_count(&self) -> usize {
        self.seg.iter().filter(|s| s.kind == SegType::Sync).count()
    }

    /// Lines transmitted.
    pub fn nlines(&self) -> usize {
        self.height / self.rows
    }

    /// The whole transmission: the extra sync and every line (no header), seconds.
    pub fn duration_s(&self) -> f64 {
        (self.pre_sync_ms + self.nlines() as f64 * self.line_ms()) / 1000.0
    }

    pub fn is_ycc(&self) -> bool {
        self.seg.iter().any(|s| s.kind == SegType::Scan && s.ch >= Ch::Y)
    }

    /// Luminance only (Robot B/W, FAX480).
    pub fn is_bw(&self) -> bool {
        let mut y = false;
        for s in self.seg {
            if s.kind == SegType::Scan {
                if s.ch != Ch::Y {
                    return false;
                }
                y = true;
            }
        }
        y
    }

    pub fn is_narrow(&self) -> bool {
        self.flags & NARROW != 0
    }
    pub fn f_sync(&self) -> f64 {
        if self.is_narrow() { N_SYNC } else { F_SYNC }
    }
    pub fn f_black(&self) -> f64 {
        if self.is_narrow() { N_BLACK } else { F_BLACK }
    }
    pub fn f_white(&self) -> f64 {
        if self.is_narrow() { N_WHITE } else { F_WHITE }
    }

    /// YCrCb to RGB as the mode has it (full range, or BT.601 studio range).
    pub fn ycc_to_rgb(&self, y: f64, cr: f64, cb: f64) -> [u8; 3] {
        if self.flags & YCC601 == 0 {
            return ycc_to_rgb(y, cr, cb);
        }
        let (y, cr, cb) = (y - 16.0, cr - 128.0, cb - 128.0);
        [
            clamp8(1.164457 * y + 1.596128 * cr),
            clamp8(1.164457 * y - 0.813022 * cr - 0.391786 * cb),
            clamp8(1.164457 * y + 2.017364 * cb),
        ]
    }

    pub fn rgb_to_ycc(&self, rgb: [u8; 3]) -> (f64, f64, f64) {
        if self.flags & YCC601 == 0 {
            return rgb_to_ycc(rgb);
        }
        let (r, g, b) = (rgb[0] as f64, rgb[1] as f64, rgb[2] as f64);
        (
            16.0 + 0.256773 * r + 0.504097 * g + 0.097900 * b,
            128.0 + 0.439187 * r - 0.367766 * g - 0.071421 * b,
            128.0 - 0.148213 * r - 0.290974 * g + 0.439187 * b,
        )
    }
}

fn clamp8(v: f64) -> u8 {
    if v < 0.0 {
        0
    } else if v > 255.0 {
        255
    } else {
        (v + 0.5) as u8
    }
}

/// Full-range YCrCb, chroma centred on 128 (as MMSSTV and slowrx have it).
pub fn ycc_to_rgb(y: f64, cr: f64, cb: f64) -> [u8; 3] {
    [
        clamp8(y + 1.402 * (cr - 128.0)),
        clamp8(y - 0.714 * (cr - 128.0) - 0.344 * (cb - 128.0)),
        clamp8(y + 1.772 * (cb - 128.0)),
    ]
}

pub fn rgb_to_ycc(rgb: [u8; 3]) -> (f64, f64, f64) {
    let y = 0.299 * rgb[0] as f64 + 0.587 * rgb[1] as f64 + 0.114 * rgb[2] as f64;
    (y, 128.0 + (rgb[0] as f64 - y) / 1.402, 128.0 + (rgb[2] as f64 - y) / 1.772)
}
