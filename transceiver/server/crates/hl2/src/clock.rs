//! The ADC clock: the Versa 5P49V5923 clock chip (I2C 0x6a, through commands 0x3c), normally from the HL2's
//! 38.4 MHz crystal (VCO 2611.2 MHz, output divider 17 = 76.8 MHz). CL1 can replace the crystal: a 10 MHz reference
//! (VCO 2880 MHz, divider 18.75) or another HL2's 76.8 MHz from its CL2 (multiplier 34). CL2 can output 10 or
//! 76.8 MHz from the same VCO. Nothing on the chip says whether its PLL locked: the caller checks the ADC's tick rate
//! against the host's clock and puts the crystal settings back if it's off.

use crate::io::Control;
use serde::{Deserialize, Serialize};
use std::io;
use std::path::Path;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RefIn {
    #[default]
    #[serde(rename = "crystal")]
    Crystal,
    /// 10 MHz on CL1.
    #[serde(rename = "10m")]
    TenMhz,
    /// Another HL2's 76.8 MHz (its CL2) on CL1.
    #[serde(rename = "76.8m")]
    Hl2,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RefOut {
    #[default]
    #[serde(rename = "off")]
    Off,
    #[serde(rename = "10m")]
    TenMhz,
    /// 76.8 MHz, for another HL2's CL1.
    #[serde(rename = "76.8m")]
    Hl2,
}

/// The config's spelling ("crystal", "10m", "76.8m"; "off" for an output) to the reference.
pub fn parse_in(s: &str) -> Option<RefIn> {
    match s {
        "crystal" => Some(RefIn::Crystal),
        "10m" => Some(RefIn::TenMhz),
        "76.8m" => Some(RefIn::Hl2),
        _ => None,
    }
}

pub fn parse_out(s: &str) -> Option<RefOut> {
    match s {
        "off" => Some(RefOut::Off),
        "10m" => Some(RefOut::TenMhz),
        "76.8m" => Some(RefOut::Hl2),
        _ => None,
    }
}

/// The config's spelling of a reference.
pub fn key_in(r: RefIn) -> &'static str {
    match r {
        RefIn::Crystal => "crystal",
        RefIn::TenMhz => "10m",
        RefIn::Hl2 => "76.8m",
    }
}

pub fn key_out(r: RefOut) -> &'static str {
    match r {
        RefOut::Off => "off",
        RefOut::TenMhz => "10m",
        RefOut::Hl2 => "76.8m",
    }
}

impl RefIn {
    /// The VCO frequency with this input: CL2's divider depends on it.
    fn vco(self) -> f64 {
        if self == RefIn::TenMhz { 2_880e6 } else { 2_611.2e6 }
    }

    pub fn name(self) -> &'static str {
        match self {
            RefIn::Crystal => "crystal",
            RefIn::TenMhz => "10 MHz on CL1",
            RefIn::Hl2 => "76.8 MHz on CL1",
        }
    }
}

impl RefOut {
    pub fn name(self) -> &'static str {
        match self {
            RefOut::Off => "off",
            RefOut::TenMhz => "10 MHz",
            RefOut::Hl2 => "76.8 MHz",
        }
    }
}

const REGS: [u8; 26] = [
    0x10, 0x13, 0x17, 0x18, 0x19, 0x1a, 0x1b, 0x21, 0x22, 0x23, 0x24, 0x25, 0x2c, 0x2d, 0x2e, 0x31, 0x32, 0x33, 0x34,
    0x35, 0x3c, 0x3d, 0x3e, 0x3f, 0x62, 0x63,
];
const FACTORY: [u8; 26] = [
    0x80, 0x00, 0x04, 0x40, 0x00, 0x00, 0x00, 0x81, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x10, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x5b, 0x00,
];

/// CL2's output from the chip's registers (its enable, configuration and divider 2) and the VCO; None: something
/// else.
fn decode_out(r: &[u8; 256], vco: f64) -> Option<RefOut> {
    if r[0x63] & 1 == 0 {
        return Some(RefOut::Off);
    }
    let int = (r[0x3d] as u32) << 4 | (r[0x3e] as u32) >> 4;
    let fr = (r[0x32] as u32) << 22 | (r[0x33] as u32) << 14 | (r[0x34] as u32) << 6 | (r[0x35] as u32) >> 2;
    let div = int as f64 + fr as f64 / 16_777_216.0;
    let f = if div > 0.0 { vco / 2.0 / div } else { 0.0 };
    if r[0x31] != 0x81 {
        None
    } else if (f / 76.8e6 - 1.0).abs() < 1e-4 {
        Some(RefOut::Hl2)
    } else if (f / 10e6 - 1.0).abs() < 1e-4 {
        Some(RefOut::TenMhz)
    } else {
        None
    }
}

fn i2c_write(ctl: &Control, reg: u8, v: u8) -> io::Result<()> {
    ctl.write(0x3c, 0x06 << 24 | 0xea << 16 | (reg as u32) << 8 | v as u32).map(|_| ())
}

fn i2c_read(ctl: &Control, reg: u8) -> io::Result<u8> {
    Ok((ctl.write(0x3c, 0x07 << 24 | 0xea << 16 | (reg as u32) << 8)?.response & 0xff) as u8)
}

/// The clock chip's state, with its crystal settings (the baseline every change returns to).
pub struct Clock {
    base: [u8; 256],
    pub cur_in: RefIn,
    pub cur_out: RefOut,
    /// CL2 was found on: which frequency isn't known, so it's set again.
    out_unknown: bool,
}

impl Clock {
    /// Reads the chip. In its crystal settings: they're the baseline (saved to `state`). Otherwise the saved
    /// baseline (or the HL2's defaults), and the chip is put back on the crystal.
    /// `keep`: the input wanted. A chip found already on it (a previous run's setting) is left as it is when the
    /// crystal settings are saved, so a reference that's in use isn't dropped for a moment.
    pub fn init(ctl: &Control, state: Option<&Path>, keep: RefIn) -> io::Result<Clock> {
        let mut base = [0u8; 256];
        let mut now = [0u8; 256];
        for (i, &r) in REGS.iter().enumerate() {
            base[r as usize] = FACTORY[i];
            now[r as usize] = i2c_read(ctl, r)?;
        }
        let crystal = now[0x10] == 0x80
            && now[0x13] == 0x00
            && now[0x17] == 0x04
            && now[0x18] == 0x40
            && now[0x2d] == 0x01
            && now[0x2e] & 0xf0 == 0x10
            && now[0x22] == 0;
        // CL2 as found: its divider gives its frequency (from this input's VCO).
        let found_in =
            if now[0x10] == 0x40 && now[0x13] == 0x03 && now[0x17] == 0x12 { RefIn::TenMhz } else { RefIn::Hl2 };
        let vco = if crystal { RefIn::Crystal.vco() } else { found_in.vco() };
        let out_found = decode_out(&now, vco);
        if crystal {
            for &r in &REGS {
                base[r as usize] = now[r as usize];
            }
            if now[0x63] != 0 {
                base[0x31] = 0; // (CL2 was left on: its baseline is off)
            }
            base[0x63] = 0;
            if let Some(p) = state {
                let text: String = REGS.iter().map(|&r| format!("{r:02x} {:02x}\n", base[r as usize])).collect();
                let _ = std::fs::write(
                    p,
                    format!("# the Versa clock chip's registers on the crystal (reg value, hex)\n{text}"),
                );
            }
            return Ok(Clock {
                base,
                cur_in: RefIn::Crystal,
                cur_out: out_found.unwrap_or(RefOut::Hl2),
                out_unknown: out_found.is_none(),
            });
        }
        let mut loaded = false;
        if let Some(text) = state.and_then(|p| std::fs::read_to_string(p).ok()) {
            let mut b = base;
            let mut seen = 0;
            for l in text.lines().filter(|l| !l.starts_with('#')) {
                let mut it = l.split_whitespace().map(|s| u8::from_str_radix(s, 16));
                if let (Some(Ok(r)), Some(Ok(v))) = (it.next(), it.next())
                    && REGS.contains(&r)
                {
                    b[r as usize] = v;
                    seen += 1;
                }
            }
            if seen >= REGS.len() {
                base = b;
                loaded = true;
            }
        }
        if !loaded {
            tracing::warn!("clock: the chip is off its crystal settings and none are saved: using the HL2's defaults");
        }
        let found = if now[0x10] == 0x40 && now[0x13] == 0x03 && now[0x17] == 0x12 {
            Some(RefIn::TenMhz)
        } else if now[0x10] == 0x40 && now[0x13] == 0x03 && now[0x17] == 0x02 {
            Some(RefIn::Hl2)
        } else {
            None
        };
        let mut c = Clock {
            base,
            cur_in: found.unwrap_or(found_in),
            cur_out: out_found.unwrap_or(RefOut::Hl2),
            out_unknown: out_found.is_none(),
        };
        if loaded && found == Some(keep) {
            // CL2's state: its divider and enable as found (the caller sets what it wants).
            return Ok(c);
        }
        c.restore(ctl, "found the clock chip off its crystal settings")?;
        Ok(c)
    }

    /// Writes in order, each read back (up to 3 tries), then reads each register's last value back again. The radio
    /// answers a write before its I2C transfer is done and drops a command that comes during one: 2 ms after each.
    fn seq(&self, ctl: &Control, w: &[(u8, u8)], what: &str) -> io::Result<()> {
        for &(r, v) in w {
            let mut done = false;
            for _ in 0..3 {
                let sent = i2c_write(ctl, r, v).is_ok();
                std::thread::sleep(Duration::from_millis(2));
                if sent && i2c_read(ctl, r).ok() == Some(v) {
                    done = true;
                    break;
                }
            }
            if !done {
                return Err(io::Error::other(format!("clock: {what}: register 0x{r:02x} did not take 0x{v:02x}")));
            }
        }
        for (i, &(r, v)) in w.iter().enumerate() {
            if w[i + 1..].iter().any(|&(r2, _)| r2 == r) {
                continue;
            }
            let got = i2c_read(ctl, r)?;
            if got != v {
                return Err(io::Error::other(format!(
                    "clock: {what}: register 0x{r:02x} reads 0x{got:02x}, wrote 0x{v:02x}"
                )));
            }
        }
        Ok(())
    }

    /// Output `out`'s divider (1: the ADC, 2: CL2): a 12-bit integer and a 24-bit fraction.
    fn divider(&self, out: u8, div: f64) -> [(u8, u8); 6] {
        let (ri, rf) = if out == 1 { (0x2d, 0x22) } else { (0x3d, 0x32) };
        let int = div.floor() as u32;
        let fr = ((div - int as f64) * 16_777_216.0).round() as u32;
        [
            (ri, (int >> 4) as u8),
            (ri + 1, ((int & 0xf) << 4) as u8 | (self.base[ri as usize + 1] & 0x0f)),
            (rf, (fr >> 22) as u8),
            (rf + 1, (fr >> 14) as u8),
            (rf + 2, (fr >> 6) as u8),
            (rf + 3, ((fr & 0x3f) << 2) as u8 | (self.base[rf as usize + 3] & 0x03)),
        ]
    }

    pub fn set_out(&mut self, ctl: &Control, out: RefOut) -> io::Result<()> {
        let b = &self.base;
        let w: Vec<(u8, u8)> = if out == RefOut::Off {
            vec![(0x63, b[0x63]), (0x31, b[0x31]), (0x62, b[0x62])]
        } else {
            // CMOS 3.3 V, divider 2 from the VCO
            let vco = if self.cur_in == RefIn::TenMhz { 2_880e6 } else { 2_611.2e6 };
            let f = if out == RefOut::TenMhz { 10e6 } else { 76.8e6 };
            let mut w = vec![(0x62, 0x3b), (0x2c, 0x00), (0x31, 0x81)];
            w.extend(self.divider(2, vco / 2.0 / f));
            w.push((0x63, 0x01));
            w
        };
        let was_on = self.cur_out != RefOut::Off && !self.out_unknown;
        self.cur_out = out; // (from here on a failure part way must be undone)
        self.out_unknown = false;
        self.seq(ctl, &w, "CL2")?;
        if out == RefOut::Hl2 && !was_on {
            let _ = ctl.write(0x39, 0x08); // the gateware's Versa sync reset: CL2 in step with CL1
        }
        Ok(())
    }

    pub fn set_in(&mut self, ctl: &Control, input: RefIn) -> io::Result<()> {
        let b = self.base;
        if self.cur_in != RefIn::Crystal && input != self.cur_in {
            // Back to the crystal: the multiplier first (the VCO goes low, never over its 2,900 MHz), then
            // divider 1, then the input.
            let mut w: Vec<(u8, u8)> = (0x17..=0x1b).map(|r| (r, b[r as usize])).collect();
            for r in [0x2d, 0x2e, 0x22, 0x23, 0x24, 0x25] {
                w.push((r, b[r as usize]));
            }
            w.extend([(0x10, 0xc4), (0x21, b[0x21]), (0x13, b[0x13]), (0x10, b[0x10])]);
            self.seq(ctl, &w, "crystal")?;
            self.cur_in = RefIn::Crystal;
        }
        if input == self.cur_in {
            return Ok(());
        }
        let w: Vec<(u8, u8)> = match input {
            RefIn::TenMhz => {
                let mut w = vec![(0x10, 0xc0), (0x13, 0x03), (0x10, 0x40)];
                w.extend(self.divider(1, 18.75));
                w.extend([(0x19, 0x00), (0x1a, 0x00), (0x1b, 0x00), (0x18, 0x00), (0x17, 0x12)]);
                w
            }
            RefIn::Hl2 => vec![(0x17, 0x02), (0x18, 0x20), (0x10, 0xc0), (0x13, 0x03), (0x10, 0x40)],
            RefIn::Crystal => vec![],
        };
        self.cur_in = input;
        self.seq(ctl, &w, input.name())
    }

    /// Input then output, as asked (CL2 off first when the input changes: its divider follows the VCO).
    pub fn apply(&mut self, ctl: &Control, input: RefIn, out: RefOut) -> io::Result<()> {
        // CL2 off first only when the VCO changes (its divider follows the VCO): crystal and 76.8 MHz in share
        // 2,611.2 MHz, so a radio fed from this one's CL2 keeps its reference across those changes.
        if self.cur_out != RefOut::Off && input.vco() != self.cur_in.vco() {
            self.set_out(ctl, RefOut::Off)?;
        }
        self.set_in(ctl, input)?;
        if self.cur_out != out || self.out_unknown {
            self.set_out(ctl, out)?;
        }
        Ok(())
    }

    /// Whether `apply` would write anything.
    pub fn differs(&self, input: RefIn, out: RefOut) -> bool {
        self.cur_in != input || self.cur_out != out || self.out_unknown
    }

    /// Back to the crystal, CL2 off; failing that, every baseline register.
    pub fn restore(&mut self, ctl: &Control, why: &str) -> io::Result<()> {
        tracing::warn!("clock: back to the crystal ({why})");
        let a = if self.cur_out != RefOut::Off && self.cur_in.vco() != RefIn::Crystal.vco() {
            self.set_out(ctl, RefOut::Off)
        } else {
            Ok(())
        };
        let b = self.set_in(ctl, RefIn::Crystal);
        if a.is_ok() && b.is_ok() {
            return Ok(());
        }
        let mut w = vec![(0x10, 0xc4)];
        w.extend(REGS.iter().filter(|&&r| r != 0x10).map(|&r| (r, self.base[r as usize])));
        w.push((0x10, self.base[0x10]));
        self.seq(ctl, &w, "crystal (all registers)")?;
        self.cur_in = RefIn::Crystal;
        self.cur_out = RefOut::Off;
        Ok(())
    }

    /// Whether the chip still has the external input's settings (the gateware's lost-clock fallback rewrites it to
    /// the crystal: from 76.8 MHz on CL1, its divider 17 still gives 76.8 MHz, so the rate check can't see that).
    pub fn still_set(&self, ctl: &Control) -> io::Result<Option<String>> {
        let (r10, r13, r17) = (i2c_read(ctl, 0x10)?, i2c_read(ctl, 0x13)?, i2c_read(ctl, 0x17)?);
        let want17 = if self.cur_in == RefIn::TenMhz { 0x12 } else { 0x02 };
        Ok(if r10 == 0x40 && r13 == 0x03 && r17 == want17 {
            None
        } else {
            Some(format!(
                "was dropped by the clock chip (0x10 {r10:02x}, 0x13 {r13:02x}, 0x17 {r17:02x}: {})",
                if r13 == 0 { "the gateware's lost-clock fallback" } else { "unexpected settings" }
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock() -> Clock {
        let mut base = [0u8; 256];
        for (i, &r) in REGS.iter().enumerate() {
            base[r as usize] = FACTORY[i];
        }
        Clock { base, cur_in: RefIn::Crystal, cur_out: RefOut::Off, out_unknown: false }
    }

    /// What `set_out` writes reads back as the same output, from either VCO.
    #[test]
    fn config_spellings_round_trip() {
        for r in [RefIn::Crystal, RefIn::TenMhz, RefIn::Hl2] {
            assert_eq!(parse_in(key_in(r)), Some(r));
        }
        for r in [RefOut::Off, RefOut::TenMhz, RefOut::Hl2] {
            assert_eq!(parse_out(key_out(r)), Some(r));
        }
        assert_eq!(parse_in("off"), None);
        assert_eq!(parse_out("crystal"), None);
    }

    #[test]
    fn cl2_registers_round_trip() {
        let c = clock();
        for input in [RefIn::Crystal, RefIn::Hl2, RefIn::TenMhz] {
            for (out, f) in [(RefOut::Hl2, 76.8e6), (RefOut::TenMhz, 10e6)] {
                let mut r = c.base;
                for (reg, v) in c.divider(2, input.vco() / 2.0 / f) {
                    r[reg as usize] = v;
                }
                r[0x31] = 0x81;
                r[0x63] = 0x01;
                assert_eq!(decode_out(&r, input.vco()), Some(out), "{input:?} {out:?}");
            }
        }
        let mut off = c.base;
        off[0x63] = 0;
        assert_eq!(decode_out(&off, RefIn::Crystal.vco()), Some(RefOut::Off));
    }

    /// The 76.8 MHz output's divider is whole (17) from the 2,611.2 MHz VCO: phase-locked to the ADC clock.
    #[test]
    fn cl2_76m8_divider_is_whole() {
        let c = clock();
        let d = c.divider(2, RefIn::Hl2.vco() / 2.0 / 76.8e6);
        assert_eq!(d[0], (0x3d, 1)); // 17 >> 4
        assert_eq!(d[1].1 >> 4, 1); // 17 & 0xf
        assert!(d[2..].iter().all(|&(_, v)| v & 0xfc == 0 || v == 0), "fraction {d:?}");
    }

    /// Crystal and another HL2's 76.8 MHz share the VCO (CL2 can stay on across them); 10 MHz doesn't.
    #[test]
    fn vco_per_input() {
        assert_eq!(RefIn::Crystal.vco(), RefIn::Hl2.vco());
        assert_ne!(RefIn::Crystal.vco(), RefIn::TenMhz.vco());
    }
}
