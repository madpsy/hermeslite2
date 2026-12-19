//! The FSK ID after a picture, as MMSSTV and QSSTV send it (SSTV Next's fskid.c): a 2100 Hz lead, a 1900 Hz start
//! bit, then six-bit characters at 45.45 baud (22 ms a bit, least significant first, 1900 Hz = 1, 2100 Hz = 0): 0x2A,
//! the callsign (ASCII - 0x20), 0x01, an XOR checksum.

use std::f64::consts::PI;

const BIT_S: f64 = 0.022;

/// Looks like a callsign: 3 to 10 of capitals, digits, `/` and `-`, with a digit and a letter.
pub fn valid_call(s: &str) -> bool {
    let n = s.len();
    if !(3..=10).contains(&n) {
        return false;
    }
    let (mut digit, mut alpha) = (false, false);
    for c in s.bytes() {
        if c.is_ascii_digit() {
            digit = true;
        } else if c.is_ascii_uppercase() {
            alpha = true;
        } else if c != b'/' && c != b'-' {
            return false;
        }
    }
    digit && alpha
}

/// The receiver: fed the discriminator's frequency, sample by sample; a callsign heard comes out of `process`.
pub struct Rx {
    fs: f64,
    win: Vec<f32>,
    wpos: usize,
    wsum: f64,
    n: i64,
    run: i64,
    run_sum: f64,
    lead: f64,
    lead_end: i64,
    offset: f64,
    /// 0: looking; 1: reading bits.
    state: i32,
    t0: i64,
    slot: i64,
    acc: f64,
    cnt: i32,
    bits: i32,
    nbits: i32,
    /// 0 the header, 1 the text, 2 the checksum.
    stage: i32,
    chk: i32,
    text: Vec<u8>,
}

impl Rx {
    pub fn new(fs: f64) -> Rx {
        let nwin = ((fs * 0.008) as usize) | 1; // (8 ms)
        Rx {
            fs,
            win: vec![0.0; nwin],
            wpos: 0,
            wsum: 0.0,
            n: 0,
            run: 0,
            run_sum: 0.0,
            lead: 0.0,
            lead_end: 0,
            offset: 0.0,
            state: 0,
            t0: 0,
            slot: 0,
            acc: 0.0,
            cnt: 0,
            bits: 0,
            nbits: 0,
            stage: 0,
            chk: 0,
            text: Vec::new(),
        }
    }

    /// Samples seen.
    pub fn samples(&self) -> i64 {
        self.n
    }

    fn reset(&mut self) {
        self.state = 0;
        self.run = 0;
        self.run_sum = 0.0;
    }

    fn symbol(&mut self, s: i32) -> Option<String> {
        if self.stage == 0 {
            if s != 0x2A {
                self.reset();
                return None;
            }
            self.stage = 1;
            self.chk = 0;
            self.text.clear();
        } else if self.stage == 1 {
            if s == 0x01 {
                self.stage = 2;
                return None;
            }
            if self.text.len() >= 12 {
                self.reset();
                return None;
            }
            self.chk ^= s;
            self.text.push((s + 0x20) as u8);
        } else {
            let t = String::from_utf8_lossy(&self.text).into_owned();
            let ok = (self.chk & 0x3F) == s && valid_call(&t);
            self.reset();
            return ok.then_some(t);
        }
        None
    }

    /// One frequency (Hz); a callsign when one has just been read.
    pub fn process(&mut self, f: f32) -> Option<String> {
        // (FM noise clicks clipped)
        let f = f.clamp(1500.0, 2500.0);
        // (the difference in single precision, as the original)
        self.wsum += (f - self.win[self.wpos]) as f64;
        self.win[self.wpos] = f;
        self.wpos += 1;
        if self.wpos == self.win.len() {
            self.wpos = 0;
        }
        let nwin = self.win.len() as i64;
        let fa = self.wsum / nwin as f64;
        let n = self.n;
        self.n += 1;
        if self.state == 0 {
            let mean = if self.run != 0 { self.run_sum / self.run as f64 } else { 0.0 };
            if self.run != 0 && (fa - mean).abs() < 60.0 {
                // (a steady tone goes on)
                self.run += 1;
                self.run_sum += fa;
                if self.run as f64 > self.fs * 0.07 && mean > 1950.0 && mean < 2250.0 {
                    self.lead = mean;
                    self.lead_end = n;
                }
                return None;
            }
            // (the edge into the 1900 Hz start bit just after a 2100 Hz lead of 70 ms or more)
            if self.lead > 0.0
                && ((n - self.lead_end) as f64) < self.fs * 0.012
                && fa < self.lead - 100.0
                && fa > self.lead - 300.0
            {
                self.offset = self.lead - 2100.0;
                let edge = n - nwin / 2;
                self.t0 = edge + (BIT_S * self.fs + 0.5) as i64;
                self.state = 1;
                self.slot = 0;
                self.acc = 0.0;
                self.cnt = 0;
                self.bits = 0;
                self.nbits = 0;
                self.stage = 0;
                self.run = 0;
                self.run_sum = 0.0;
                self.lead = 0.0;
                return None;
            }
            if self.lead > 0.0 && (n - self.lead_end) as f64 >= self.fs * 0.012 {
                self.lead = 0.0;
            }
            self.run = 1;
            self.run_sum = fa;
            return None;
        }
        // (the data bits: the middle half of each 22 ms slot averaged)
        let pos = (n - self.t0) as f64 / (BIT_S * self.fs);
        if pos < 0.0 {
            return None;
        }
        let slot = pos as i64;
        let frac = pos - slot as f64;
        let mut out = None;
        if slot != self.slot {
            if self.cnt == 0 {
                self.reset();
                return None;
            }
            let av = self.acc / self.cnt as f64 - self.offset;
            if !(1700.0..=2350.0).contains(&av) {
                self.reset();
                return None;
            }
            let bit = (av < 2000.0) as i32;
            self.bits |= bit << self.nbits;
            self.nbits += 1;
            if self.nbits == 6 {
                let s = self.bits;
                self.bits = 0;
                self.nbits = 0;
                out = self.symbol(s);
                if self.state == 0 {
                    return out;
                }
            }
            self.slot = slot;
            self.acc = 0.0;
            self.cnt = 0;
        }
        if frac > 0.25 && frac < 0.75 {
            self.acc += f as f64;
            self.cnt += 1;
        }
        out
    }
}

struct Gen {
    x: Vec<f32>,
    ph: f64,
    fs: f64,
    mirror: f64,
}

impl Gen {
    fn tone(&mut self, hz: f64, sec: f64) {
        let hz = if self.mirror > 0.0 { self.mirror - hz } else { hz };
        let k = (sec * self.fs + 0.5) as i64;
        for _ in 0..k {
            self.x.push((0.7 * self.ph.sin()) as f32);
            self.ph += 2.0 * PI * hz / self.fs;
            if self.ph > 2.0 * PI {
                self.ph -= 2.0 * PI;
            }
        }
    }
    fn tchar(&mut self, c: i32) {
        for i in 0..6 {
            self.tone(if (c >> i) & 1 != 0 { 1900.0 } else { 2100.0 }, BIT_S);
        }
    }
}

/// The ID's tones for `call` at `fs` (peak 0.7), the tone before it at `lead_hz` (1500 Hz; after a narrow-mode
/// picture 1900 Hz).
pub fn tx(call: &str, fs: f64, lead_hz: f64) -> Vec<f32> {
    tx_from(call, fs, lead_hz, 0.0, 0.0)
}

/// As [`tx`], its oscillator starting at phase `ph` (radians: where the picture's left off, so the join is smooth),
/// and every tone `f` sent as `mirror_hz - f` unless that's 0 (as the picture's: `tx::TxOpts::mirror_hz`).
pub fn tx_from(call: &str, fs: f64, lead_hz: f64, ph: f64, mirror_hz: f64) -> Vec<f32> {
    let mut g = Gen { x: Vec::new(), ph, fs, mirror: mirror_hz };
    g.tone(lead_hz, 0.3);
    g.tone(2100.0, 0.1);
    g.tone(1900.0, BIT_S);
    g.tchar(0x2A);
    let mut chk = 0;
    for c in call.bytes().take(12) {
        let c = c.to_ascii_uppercase() as i32;
        if !(0x20..=0x5F).contains(&c) {
            continue;
        }
        let c = c - 0x20;
        chk ^= c;
        g.tchar(c);
    }
    g.tchar(0x01);
    g.tchar(chk & 0x3F);
    g.tone(1900.0, 0.1);
    // (a short fade against clicks)
    let n = g.x.len();
    for i in 0..64.min(n) {
        g.x[n - 1 - i] *= i as f32 / 64.0;
    }
    g.x
}
