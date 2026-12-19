//! The WSPR encoder, as WSJT-X transmits it: a message to its 50 bits ([`pack`]: types 1, 2 and 3), the bits to
//! 162 channel symbols ([`symbols`]: the K=32, r=1/2 convolutional code, the bit-reversal interleaver and the sync
//! vector) and the symbols to audio ([`wave`]: continuous-phase 4-FSK, 12000/8192 Hz between tones, the Tx frequency
//! at their centre).
//!
//! ```
//! let p = wspr::pack("K1ABC FN42 37").unwrap();
//! assert_eq!((p.kind, p.sent.as_str()), (1, "K1ABC FN42 37"));
//! let audio = wspr::wave(&wspr::symbols(&p.data), 1500.0, 48000);
//! assert_eq!(audio.len(), 162 * 32768);
//! ```
//!
//! Derived from WSJT-X (lib/genwspr.f90, wqencode.f90, packjt.f90's packcall, packgrid, packpfx and pack50,
//! encode232.f90 and conv232.f90, inter_wspr.f90, hash.f90 and lib/wsprd/nhash.c; Modulator/Modulator.cpp and
//! widgets/mainwindow.cpp for the waveform), copyright Joe Taylor, K1JT, Steven Franke, K9AN, and the WSJT-X
//! developers, under the GNU GPL v3; and so is this. The symbols are checked against WSJT-X's wsprsim.

mod hash;

pub use hash::nhash;

/// Channel symbols in a transmission.
pub const SYMBOLS: usize = 162;
/// Samples per symbol at 12 kHz (0.683 s symbols).
pub const NSPS: usize = 8192;
/// Hz between tones (the symbol rate).
pub const TONE_SPACING: f64 = 12000.0 / 8192.0;
/// The transmission, s (162 symbols).
pub const DURATION: f64 = SYMBOLS as f64 * NSPS as f64 / 12000.0;
/// The period: transmissions start in even UTC minutes.
pub const PERIOD_S: u32 = 120;
/// Where the signal starts in its period (WSJT-X's modulator), ms.
pub const START_MS: u32 = 1000;

/// The power levels a message can carry, dBm: 0 to 60, ending in 0, 3 or 7.
pub const LEVELS: [i32; 19] = [0, 3, 7, 10, 13, 17, 20, 23, 27, 30, 33, 37, 40, 43, 47, 50, 53, 57, 60];

/// A packed message: its 50 bits (in 11 bytes, with the encoder's tail of zeros) and what it says.
#[derive(Clone, Debug, PartialEq)]
pub struct Packed {
    pub data: [u8; 11],
    /// 1: call, 4-character locator, power. 2: a compound call (prefix or suffix) and power. 3: the call's hash, a
    /// 6-character locator, power.
    pub kind: u8,
    /// The message as it goes out (the power rounded to a level WSPR carries).
    pub sent: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PackError {
    Empty,
    /// Not one of the three shapes: what it should be.
    Shape(&'static str),
    Call(String),
    Locator(String),
    Power(String),
}

impl std::fmt::Display for PackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PackError::Empty => write!(f, "no message"),
            PackError::Shape(s) => write!(f, "{s}"),
            PackError::Call(c) => write!(f, "{c:?} isn't a callsign WSPR can send"),
            PackError::Locator(g) => write!(f, "{g:?} isn't a locator WSPR can send"),
            PackError::Power(p) => write!(f, "{p:?} isn't a power in dBm (0–60)"),
        }
    }
}

impl std::error::Error for PackError {}

/// The power to a level WSPR carries (wqencode: clamped to 0–60, the last digit to 0, 3 or 7).
pub fn level(dbm: i32) -> i32 {
    const NU: [i32; 10] = [0, -1, 1, 0, -1, 2, 1, 0, -1, 1];
    let d = dbm.clamp(0, 60);
    d + NU[(d % 10) as usize]
}

fn nchar(c: u8) -> u32 {
    match c {
        b'0'..=b'9' => (c - b'0') as u32,
        b'A'..=b'Z' => (c - b'A') as u32 + 10,
        _ => 36,
    }
}

/// packcall: a standard callsign (up to 6 characters, a digit in its second or third) to 28 bits.
fn packcall(call: &str) -> Option<u32> {
    if call.len() > 6 || !call.is_ascii() {
        return None;
    }
    let mut c = call.to_string();
    // (WSJT-X's work-arounds for Swaziland's and Guinea's prefixes)
    if c.starts_with("3DA0") {
        c = format!("3D0{}", &c[4..]);
    }
    if c.starts_with("3X") && c.as_bytes().get(2).is_some_and(u8::is_ascii_uppercase) {
        c = format!("Q{}", &c[2..]);
    }
    let mut b = [b' '; 6];
    b[..c.len().min(6)].copy_from_slice(&c.as_bytes()[..c.len().min(6)]);
    let tmp: [u8; 6] = if b[2].is_ascii_digit() {
        b
    } else if b[1].is_ascii_digit() {
        if b[5] != b' ' {
            return None;
        }
        [b' ', b[0], b[1], b[2], b[3], b[4]]
    } else {
        return None;
    };
    let letter_or_space = |x: u8| x.is_ascii_uppercase() || x == b' ';
    let ok = (letter_or_space(tmp[0]) || tmp[0].is_ascii_digit())
        && (tmp[1].is_ascii_uppercase() || tmp[1].is_ascii_digit())
        && tmp[2].is_ascii_digit()
        && letter_or_space(tmp[3])
        && letter_or_space(tmp[4])
        && letter_or_space(tmp[5]);
    if !ok {
        return None;
    }
    let mut n = nchar(tmp[0]);
    n = 36 * n + nchar(tmp[1]);
    n = 10 * n + nchar(tmp[2]);
    n = 27 * n + nchar(tmp[3]) - 10;
    n = 27 * n + nchar(tmp[4]) - 10;
    n = 27 * n + nchar(tmp[5]) - 10;
    Some(n)
}

/// packgrid for a 4-character locator (the only kind a WSPR message carries here): 15 bits.
fn packgrid(g: &str) -> Option<u32> {
    let b = g.as_bytes();
    if b.len() != 4
        || !(b'A'..=b'R').contains(&b[0])
        || !(b'A'..=b'R').contains(&b[1])
        || !b[2].is_ascii_digit()
        || !b[3].is_ascii_digit()
    {
        return None;
    }
    // (packgrid's grid2deg of the square's middle, as wsprsim's pack_grid4_power has it)
    let c = |i: usize| (b[i] - if i < 2 { b'A' } else { b'0' }) as u32;
    Some((179 - 10 * c(0) - c(2)) * 180 + 10 * c(1) + c(3))
}

/// pack50: 28 + 22 bits into the first 7 bytes (the rest zero: the encoder's tail).
fn pack50(n1: u32, n2: u32) -> [u8; 11] {
    let mut d = [0u8; 11];
    d[0] = (n1 >> 20) as u8;
    d[1] = (n1 >> 12) as u8;
    d[2] = (n1 >> 4) as u8;
    d[3] = (((n1 & 15) << 4) | ((n2 >> 18) & 15)) as u8;
    d[4] = (n2 >> 10) as u8;
    d[5] = (n2 >> 2) as u8;
    d[6] = ((n2 & 3) << 6) as u8;
    d
}

fn power(s: &str) -> Result<i32, PackError> {
    s.parse::<i32>().map(level).map_err(|_| PackError::Power(s.into()))
}

/// packpfx: a call with a prefix (1–3 characters) or a suffix (one character, or a number 10–99).
fn packpfx(call: &str) -> Result<(u32, u32, u32), PackError> {
    let bad = || PackError::Call(call.into());
    let i = call.find('/').ok_or_else(bad)?;
    let (head, tail) = (&call[..i], &call[i + 1..]);
    if tail.contains('/') || head.is_empty() || tail.is_empty() {
        return Err(bad());
    }
    let code = |c: u8, other: u32| match c {
        b'0'..=b'9' => (c - b'0') as u32,
        b'A'..=b'Z' => (c - b'A') as u32 + 10,
        _ => other,
    };
    if tail.len() == 1 {
        // (a one-character suffix)
        let n1 = packcall(head).ok_or_else(bad)?;
        Ok((n1, 60000 - 32768 + code(tail.as_bytes()[0], 38), 1))
    } else if tail.len() == 2 {
        // (a two-digit suffix, /10 to /99)
        let t = tail.as_bytes();
        if !t[0].is_ascii_digit() || !t[1].is_ascii_digit() {
            return Err(bad());
        }
        let n1 = packcall(head).ok_or_else(bad)?;
        Ok((n1, 60000 + 26 + 10 * (t[0] - b'0') as u32 + (t[1] - b'0') as u32, 1))
    } else {
        // (a prefix of 1 to 3 characters, right-justified with spaces)
        if head.len() > 3 {
            return Err(bad());
        }
        let n1 = packcall(tail).ok_or_else(bad)?;
        let pfx = format!("{head:>3}");
        let mut ng = 0u32;
        for &c in pfx.as_bytes() {
            ng = 37 * ng + code(c, 36);
        }
        Ok(if ng >= 32768 { (n1, ng - 32768, 1) } else { (n1, ng, 0) })
    }
}

/// A message (any case, any spacing) to its 50 bits: "K1ABC FN42 37" (type 1), "PJ4/K1ABC 37" (type 2) or
/// "<PJ4/K1ABC> FK52UD 37" (type 3), as WSJT-X's wqencode packs them.
pub fn pack(text: &str) -> Result<Packed, PackError> {
    let msg = text.split_whitespace().collect::<Vec<_>>().join(" ").to_ascii_uppercase();
    if msg.is_empty() {
        return Err(PackError::Empty);
    }
    let w: Vec<&str> = msg.split(' ').collect();
    const SHAPES: &str = "a WSPR message is CALL GRID dBm, PFX/CALL dBm or <CALL> GRID6 dBm";
    if w[0].starts_with('<') {
        // Type 3: the call's hash; the 6-character locator as a call (its first character moved to the end).
        let [c, g, p] = w[..] else { return Err(PackError::Shape(SHAPES)) };
        let call = c
            .strip_prefix('<')
            .and_then(|c| c.strip_suffix('>'))
            .filter(|c| !c.is_empty())
            .ok_or(PackError::Shape(SHAPES))?;
        if call.contains(['<', '>']) {
            return Err(PackError::Call(call.into()));
        }
        let gb = g.as_bytes();
        let six =
            gb.len() == 6 && gb[4].is_ascii_uppercase() && gb[5].is_ascii_uppercase() && gb[4] <= b'X' && gb[5] <= b'X';
        if (!six && gb.len() != 4) || packgrid(&g[..4]).is_none() {
            return Err(PackError::Locator(g.into()));
        }
        let call2 = format!("{}{}", &g[1..], &g[..1]);
        let n1 = packcall(&call2).ok_or_else(|| PackError::Locator(g.into()))?;
        let dbm = power(p)?;
        let ih = nhash(call.as_bytes(), 146);
        let ntype = -(dbm + 1);
        let n2 = (128 * ih as i32 + ntype + 64) as u32;
        return Ok(Packed { data: pack50(n1, n2), kind: 3, sent: format!("<{call}> {g} {dbm}") });
    }
    if w[0].contains('/') {
        // Type 2: a compound call and power.
        let [c, p] = w[..] else { return Err(PackError::Shape(SHAPES)) };
        let (n1, ng, nadd) = packpfx(c)?;
        let dbm = power(p)?;
        let ntype = dbm + 1 + nadd as i32;
        let n2 = 128 * ng + ntype as u32 + 64;
        return Ok(Packed { data: pack50(n1, n2), kind: 2, sent: format!("{c} {dbm}") });
    }
    // Type 1: a standard call, a 4-character locator, power.
    let [c, g, p] = w[..] else { return Err(PackError::Shape(SHAPES)) };
    if c.len() < 2 || c.len() > 6 {
        return Err(PackError::Call(c.into()));
    }
    let n1 = packcall(c).ok_or_else(|| PackError::Call(c.into()))?;
    let ng = packgrid(g).ok_or_else(|| PackError::Locator(g.into()))?;
    let dbm = power(p)?;
    let n2 = 128 * ng + (dbm + 64) as u32;
    Ok(Packed { data: pack50(n1, n2), kind: 1, sent: format!("{c} {g} {dbm}") })
}

/// The 162 channel symbols (0–3) for a packed message: encode232, inter_wspr, then the sync vector.
pub fn symbols(data: &[u8; 11]) -> [u8; SYMBOLS] {
    const NPOLY1: u32 = 0xF2D0_5351;
    const NPOLY2: u32 = 0xE461_3C47;
    // (encode232: each output bit the parity of the state under a polynomial)
    let bit = |x: u32| (x.count_ones() & 1) as u8;
    let mut sym = [0u8; SYMBOLS];
    let mut nstate: u32 = 0;
    let mut k = 0;
    'out: for &byte in data {
        for i in (0..8).rev() {
            nstate = (nstate << 1) | ((byte >> i) & 1) as u32;
            sym[k] = bit(nstate & NPOLY1);
            sym[k + 1] = bit(nstate & NPOLY2);
            k += 2;
            if k >= SYMBOLS {
                break 'out;
            }
        }
    }
    // inter_wspr: symbol i goes to the bit reversal of the i-th 8-bit number whose reversal is under 162
    let mut out = [0u8; SYMBOLS];
    let mut i = 0;
    for n in 0u16..256 {
        let j = (n as u8).reverse_bits() as usize;
        if j < SYMBOLS {
            out[j] = sym[i];
            i += 1;
        }
    }
    for (o, &s) in out.iter_mut().zip(SYNC.iter()) {
        *o = s + 2 * *o;
    }
    out
}

/// The sync vector (npr3).
pub const SYNC: [u8; SYMBOLS] = [
    1, 1, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 1, 1, 0, 0, 0, 1, 0, 0, 1, 0, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 1,
    0, 1, 0, 0, 0, 0, 0, 0, 1, 0, 1, 1, 0, 0, 1, 1, 0, 1, 0, 0, 0, 1, 1, 0, 1, 0, 0, 0, 0, 1, 1, 0, 1, 0, 1, 0, 1, 0,
    1, 0, 0, 1, 0, 0, 1, 0, 1, 1, 0, 0, 0, 1, 1, 0, 1, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 1, 0, 0, 1, 1, 1, 0,
    1, 1, 0, 0, 1, 1, 0, 1, 0, 0, 0, 1, 1, 1, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 1, 0,
    1, 1, 0, 0, 0, 1, 1, 0, 0, 0,
];

/// Samples per symbol at `rate` (a multiple of 375 Hz: 12 and 48 kHz are).
pub fn samples_per_symbol(rate: u32) -> usize {
    assert!((NSPS as u64 * rate as u64).is_multiple_of(12_000), "{rate} Hz isn't a whole number of samples a symbol");
    (NSPS as u64 * rate as u64 / 12_000) as usize
}

/// The symbols as audio at `rate`, peak 1, the Tx frequency `center_hz` at the middle of the four tones (WSJT-X's
/// modulator: continuous phase, each tone `TONE_SPACING` apart from `center_hz` − 1.5 spacings; the amplitude decays
/// by 0.98 a sample over the last 0.017 of a symbol).
pub fn wave(symbols: &[u8; SYMBOLS], center_hz: f64, rate: u32) -> Vec<f32> {
    let nsps = samples_per_symbol(rate);
    let f0 = center_hz - 1.5 * TONE_SPACING;
    let total = SYMBOLS * nsps;
    // (the modulator's i0 at 48 kHz, scaled to this rate)
    let i0 = ((SYMBOLS as f64 - 0.017) * nsps as f64) as usize;
    let decay = 0.98f64.powf(48_000.0 / rate as f64);
    let mut out = Vec::with_capacity(total);
    let mut phi = 0.0f64;
    let mut amp = 1.0f64;
    let tau = std::f64::consts::TAU;
    for (k, &s) in symbols.iter().enumerate() {
        let dphi = tau * (f0 + s as f64 * TONE_SPACING) / rate as f64;
        for j in 0..nsps {
            phi += dphi;
            if phi > tau {
                phi -= tau;
            }
            if k * nsps + j > i0 {
                amp *= decay;
            }
            out.push((amp * phi.sin()) as f32);
        }
    }
    out
}

#[cfg(test)]
mod tests;
