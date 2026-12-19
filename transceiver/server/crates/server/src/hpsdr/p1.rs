//! HPSDR Protocol 1 ("Metis"), the radio's side, as a Hermes-Lite 2 speaks it: discovery, start/stop, the host's
//! 1032-byte EP2 datagrams (command and control, transmit I/Q) and our EP6 datagrams (receive I/Q, status). The wire
//! format only: what it means for the radio is `session`'s.
//!
//! Every datagram but discovery and start/stop is 8 bytes of header (EF FE 01, the endpoint, a 32-bit sequence) and
//! two 512-byte frames, each 7F 7F 7F, C0..C4 and 504 bytes of samples. Big-endian throughout.

use num_complex::Complex32;

/// The datagram's size (header and two frames).
pub const DGRAM: usize = 1032;
/// The samples' bytes in one frame.
const PAYLOAD: usize = 504;
/// Frequency registers reach seven receivers (0x04..0x10).
pub const MAX_RX: usize = 7;
/// The receivers we say we have (as a stock HL2's gateware does).
pub const ADVERTISED_RX: u8 = 4;
/// The four rates, by the 2-bit code in register 0's C1.
pub const RATES: [u32; 4] = [48_000, 96_000, 192_000, 384_000];
/// The board we answer as: a Hermes-Lite (2: by the version, ≥ 40.0).
pub const BOARD_HL: u8 = 6;
/// The gateware version we answer with (74.2, the stock release the radio's own transmitter is modelled on).
pub const VERSION: (u8, u8) = (74, 2);

/// A datagram from the host.
#[derive(Debug, PartialEq)]
pub enum Packet<'a> {
    Discover,
    /// Start (`run`) or stop the stream to the host.
    StartStop {
        run: bool,
    },
    /// Command and control and transmit I/Q (endpoint 2): its two frames.
    Data {
        seq: u32,
        frames: [Frame<'a>; 2],
    },
    /// Anything else (programming, set-IP, another endpoint, the wrong size): ignored.
    Other,
}

/// One of a host datagram's frames: MOX, a register and its four bytes, and the samples.
#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Frame<'a> {
    pub mox: bool,
    /// The register's address (C0 with MOX masked off: even, 0x00..0xFE).
    pub addr: u8,
    pub c: [u8; 4],
    payload: &'a [u8],
}

impl Frame<'_> {
    /// Its 63 transmit samples (16-bit I and Q, after the 16-bit left and right audio; full scale 1).
    pub fn tx_iq(&self) -> impl Iterator<Item = Complex32> + '_ {
        self.payload.chunks_exact(8).map(|s| {
            let i = i16::from_be_bytes([s[4], s[5]]) as f32 / 32_768.0;
            let q = i16::from_be_bytes([s[6], s[7]]) as f32 / 32_768.0;
            Complex32::new(i, q)
        })
    }
}

/// What the host sent.
pub fn parse(b: &[u8]) -> Packet<'_> {
    if b.len() < 3 || b[0] != 0xEF || b[1] != 0xFE {
        return Packet::Other;
    }
    match b[2] {
        // (63 bytes from most programs; some send 60 or 64: any length will do)
        0x02 => Packet::Discover,
        0x04 if b.len() >= 4 => Packet::StartStop { run: b[3] & 1 != 0 },
        0x01 if b.len() == DGRAM && b[3] == 0x02 => {
            let frame = |o: usize| -> Option<Frame<'_>> {
                let f = &b[o..o + 512];
                (f[..3] == [0x7F; 3]).then(|| Frame {
                    mox: f[3] & 1 != 0,
                    addr: f[3] & 0xFE,
                    c: [f[4], f[5], f[6], f[7]],
                    payload: &f[8..],
                })
            };
            match (frame(8), frame(520)) {
                (Some(a), Some(b2)) => {
                    Packet::Data { seq: u32::from_be_bytes([b[4], b[5], b[6], b[7]]), frames: [a, b2] }
                }
                _ => Packet::Other,
            }
        }
        _ => Packet::Other,
    }
}

/// The discovery reply (60 bytes): available or busy (streaming to another host), our identity, version and
/// receivers.
pub fn discovery_reply(mac: [u8; 6], busy: bool) -> [u8; 60] {
    let mut r = [0u8; 60];
    r[0] = 0xEF;
    r[1] = 0xFE;
    r[2] = if busy { 3 } else { 2 };
    r[3..9].copy_from_slice(&mac);
    r[9] = VERSION.0;
    r[10] = BOARD_HL;
    r[19] = ADVERTISED_RX;
    r[21] = VERSION.1;
    r
}

/// The host's settings as its registers have them so far.
#[derive(Debug, Clone, PartialEq)]
pub struct Control {
    pub rate: u32,
    /// Receivers asked for (1..=12; the frequencies reach `MAX_RX`).
    pub nrx: usize,
    pub rx_hz: [u32; MAX_RX],
    pub tx_hz: u32,
    /// The drive (0..255; the HL2 uses its top 4 bits).
    pub drive: u8,
    pub mox: bool,
}

impl Default for Control {
    fn default() -> Self {
        Control { rate: RATES[0], nrx: 1, rx_hz: [0; MAX_RX], tx_hz: 0, drive: 0, mox: false }
    }
}

impl Control {
    /// One frame's command: MOX, and its register if it's one we act on (the rest: the radio's own hardware,
    /// filters, attenuators, the codec, I2C, are ours to run, not the program's).
    pub fn apply(&mut self, f: &Frame) {
        self.mox = f.mox;
        let word = u32::from_be_bytes(f.c);
        match f.addr {
            0x00 => {
                self.rate = RATES[(f.c[0] & 3) as usize];
                self.nrx = ((f.c[3] >> 3) & 0x0F) as usize + 1;
            }
            0x02 => self.tx_hz = word,
            0x04..=0x10 => self.rx_hz[((f.addr - 0x04) / 2) as usize] = word,
            0x12 => self.drive = f.c[0],
            _ => {}
        }
    }

    /// The HL2's 4-bit drive.
    pub fn drive4(&self) -> u8 {
        self.drive >> 4
    }
}

/// Receive samples a frame carries for `nrx` receivers (each round: I/Q of every receiver, then a mic sample).
pub fn per_frame(nrx: usize) -> usize {
    PAYLOAD / (6 * nrx.max(1) + 2)
}

/// ... and a datagram (two frames).
pub fn per_dgram(nrx: usize) -> usize {
    2 * per_frame(nrx)
}

/// What the radio reports in the status banks.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Status {
    /// The radio's PTT input.
    pub ptt: bool,
    pub overload: bool,
    /// The TX FIFO ran dry (HL2: bank 0 C3 bit 7).
    pub underrun: bool,
    /// The HL2's raw slow-ADC readings: temperature, forward and reverse power, the PA current.
    pub temp: u16,
    pub fwd: u16,
    pub rev: u16,
    pub current: u16,
}

/// Our datagrams to the host (endpoint 6): its sequence, and the status bank each frame carries in turn.
#[derive(Debug, Default)]
pub struct Ep6 {
    seq: u32,
    bank: u8,
}

/// −1..1 to 24 bits, big-endian.
fn put24(out: &mut [u8], x: f32) {
    let v = (x * 8_388_607.0).round().clamp(-8_388_607.0, 8_388_607.0) as i32;
    out[..3].copy_from_slice(&v.to_be_bytes()[1..]);
}

impl Ep6 {
    /// A datagram: `rx` holds each receiver's next `per_dgram(rx.len())` samples.
    pub fn dgram(&mut self, rx: &[&[Complex32]], st: &Status) -> [u8; DGRAM] {
        let n = rx.len().max(1);
        let per = per_frame(n);
        debug_assert!(rx.iter().all(|r| r.len() >= 2 * per));
        let mut d = [0u8; DGRAM];
        d[..4].copy_from_slice(&[0xEF, 0xFE, 0x01, 0x06]);
        d[4..8].copy_from_slice(&self.seq.to_be_bytes());
        self.seq = self.seq.wrapping_add(1);
        for (k, f) in [8usize, 520].into_iter().enumerate() {
            let fr = &mut d[f..f + 512];
            fr[..3].copy_from_slice(&[0x7F; 3]);
            let (c0, c) = self.bank(st);
            fr[3] = c0;
            fr[4..8].copy_from_slice(&c);
            let round = 6 * n + 2;
            for s in 0..per {
                let o = 8 + s * round;
                for (r, x) in rx.iter().enumerate() {
                    let z = x[k * per + s];
                    put24(&mut fr[o + 6 * r..], z.re);
                    put24(&mut fr[o + 6 * r + 3..], z.im);
                }
                // (the mic: silent)
            }
        }
        d
    }

    /// The next status bank: 0 (overload, the FIFO, the version), 1 (temperature, forward power), 2 (reverse power,
    /// the current).
    fn bank(&mut self, st: &Status) -> (u8, [u8; 4]) {
        let b = self.bank;
        self.bank = (self.bank + 1) % 3;
        let c = match b {
            0 => [u8::from(st.overload), 0, if st.underrun { 0x80 } else { 0 }, VERSION.0],
            1 => {
                let (t, f) = (st.temp.to_be_bytes(), st.fwd.to_be_bytes());
                [t[0], t[1], f[0], f[1]]
            }
            _ => {
                let (r, a) = (st.rev.to_be_bytes(), st.current.to_be_bytes());
                [r[0], r[1], a[0], a[1]]
            }
        };
        ((b << 3) | u8::from(st.ptt), c)
    }
}

/// The host's side, for tests: what a program sends and how it reads what we send.
#[cfg(test)]
pub mod host {
    use super::*;

    /// A host datagram: two frames' C0 (MOX in bit 0) and C1..C4, and 126 transmit samples.
    pub fn ep2(seq: u32, cc: [(u8, [u8; 4]); 2], iq: &[Complex32]) -> Vec<u8> {
        let mut d = vec![0u8; DGRAM];
        d[..4].copy_from_slice(&[0xEF, 0xFE, 0x01, 0x02]);
        d[4..8].copy_from_slice(&seq.to_be_bytes());
        for (k, f) in [8usize, 520].into_iter().enumerate() {
            d[f..f + 3].copy_from_slice(&[0x7F; 3]);
            d[f + 3] = cc[k].0;
            d[f + 4..f + 8].copy_from_slice(&cc[k].1);
            for s in 0..63 {
                let z = iq.get(k * 63 + s).copied().unwrap_or_default();
                let o = f + 8 + 8 * s;
                let q = |x: f32| ((x * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16).to_be_bytes();
                d[o + 4..o + 6].copy_from_slice(&q(z.re));
                d[o + 6..o + 8].copy_from_slice(&q(z.im));
            }
        }
        d
    }

    /// Register 0: the rate's code, receivers, duplex.
    pub fn config(mox: bool, rate: u32, nrx: usize) -> (u8, [u8; 4]) {
        let code = RATES.iter().position(|&r| r == rate).unwrap() as u8;
        (u8::from(mox), [code, 0, 0, 0x04 | (((nrx - 1) as u8) << 3)])
    }

    /// A frequency register (0x02 TX, 0x04 + 2k RX k+1) or the drive (0x12).
    pub fn reg(mox: bool, addr: u8, word: u32) -> (u8, [u8; 4]) {
        (addr | u8::from(mox), word.to_be_bytes())
    }

    /// One of our datagrams read as a program reads it: the sequence, each frame's C0..C4, each receiver's samples.
    pub fn read_ep6(d: &[u8], nrx: usize) -> (u32, [[u8; 5]; 2], Vec<Vec<Complex32>>) {
        assert_eq!(d.len(), DGRAM);
        assert_eq!(&d[..4], &[0xEF, 0xFE, 0x01, 0x06]);
        let per = per_frame(nrx);
        let mut rx = vec![Vec::new(); nrx];
        let mut cc = [[0u8; 5]; 2];
        for (k, f) in [8usize, 520].into_iter().enumerate() {
            assert_eq!(&d[f..f + 3], &[0x7F; 3]);
            cc[k].copy_from_slice(&d[f + 3..f + 8]);
            for s in 0..per {
                let o = f + 8 + s * (6 * nrx + 2);
                for (r, v) in rx.iter_mut().enumerate() {
                    let g = |p: usize| {
                        ((((d[p] as i32) << 24) | ((d[p + 1] as i32) << 16) | ((d[p + 2] as i32) << 8)) >> 8) as f32
                            / 8_388_608.0
                    };
                    v.push(Complex32::new(g(o + 6 * r), g(o + 6 * r + 3)));
                }
            }
        }
        (u32::from_be_bytes([d[4], d[5], d[6], d[7]]), cc, rx)
    }
}

#[cfg(test)]
mod tests {
    use super::host::*;
    use super::*;

    #[test]
    fn discovery_and_start_stop() {
        let mut q = [0u8; 63];
        q[..3].copy_from_slice(&[0xEF, 0xFE, 0x02]);
        assert_eq!(parse(&q), Packet::Discover);
        let r = discovery_reply([0, 0x1C, 0xC0, 1, 2, 3], false);
        // (status 2: free; the MAC; 74, board 6, 4 receivers, minor 2: a program reads 742 ≥ 400, an HL2)
        assert_eq!(r.len(), 60);
        assert_eq!(&r[..11], &[0xEF, 0xFE, 2, 0, 0x1C, 0xC0, 1, 2, 3, 74, 6]);
        assert_eq!((r[19], r[21]), (4, 2));
        assert_eq!(10 * r[9] as u32 + r[21] as u32, 742);
        assert_eq!(discovery_reply([0; 6], true)[2], 3, "busy");

        let mut s = [0u8; 64];
        s[..4].copy_from_slice(&[0xEF, 0xFE, 0x04, 0x01]);
        assert_eq!(parse(&s), Packet::StartStop { run: true });
        s[3] = 0x03;
        assert_eq!(parse(&s), Packet::StartStop { run: true }, "with the bandscope: we have none, the I/Q runs");
        s[3] = 0;
        assert_eq!(parse(&s), Packet::StartStop { run: false });
        assert_eq!(parse(&[0xEF, 0xFE, 0x03, 0x02]), Packet::Other, "erase: never");
        assert_eq!(parse(&[0xEE, 0xFE, 0x02]), Packet::Other);
    }

    #[test]
    fn a_hosts_datagram() {
        let iq: Vec<Complex32> = (0..126).map(|k| Complex32::new(k as f32 / 200.0, -(k as f32) / 400.0)).collect();
        let d = ep2(7, [config(false, 192_000, 3), reg(true, 0x06, 7_074_000)], &iq);
        let Packet::Data { seq, frames } = parse(&d) else { panic!() };
        assert_eq!(seq, 7);
        assert_eq!((frames[0].mox, frames[0].addr), (false, 0x00));
        assert_eq!((frames[1].mox, frames[1].addr), (true, 0x06));
        let got: Vec<Complex32> = frames.iter().flat_map(|f| f.tx_iq()).collect();
        assert_eq!(got.len(), 126);
        for (a, b) in got.iter().zip(&iq) {
            assert!((a - b).norm() < 1.0 / 16_000.0, "{a} {b}");
        }
        // (the wrong size, or a frame without its sync: ignored)
        assert_eq!(parse(&d[..1031]), Packet::Other);
        let mut bad = d.clone();
        bad[521] = 0;
        assert_eq!(parse(&bad), Packet::Other);
    }

    #[test]
    fn registers() {
        let mut c = Control::default();
        let d = ep2(0, [config(false, 384_000, 4), reg(false, 0x02, 14_074_000)], &[]);
        let Packet::Data { frames, .. } = parse(&d) else { panic!() };
        frames.iter().for_each(|f| c.apply(f));
        assert_eq!((c.rate, c.nrx, c.tx_hz, c.mox), (384_000, 4, 14_074_000, false));
        // RX1..RX7 at 0x04..0x10; the drive's top 4 bits; MOX with the last frame's.
        for k in 0..MAX_RX {
            let d = ep2(1, [reg(false, 0x04 + 2 * k as u8, 1_000_000 + k as u32), (0x12 | 1, [0xA7, 0x08, 0, 0])], &[]);
            let Packet::Data { frames, .. } = parse(&d) else { panic!() };
            frames.iter().for_each(|f| c.apply(f));
        }
        assert_eq!(c.rx_hz, [1_000_000, 1_000_001, 1_000_002, 1_000_003, 1_000_004, 1_000_005, 1_000_006]);
        assert_eq!((c.drive, c.drive4(), c.mox), (0xA7, 10, true));
        // Twelve receivers asked: the count is the program's (beyond seven, no frequencies).
        let d = ep2(2, [config(false, 48_000, 12), reg(false, 0x2E, 0)], &[]);
        let Packet::Data { frames, .. } = parse(&d) else { panic!() };
        frames.iter().for_each(|f| c.apply(f));
        assert_eq!((c.nrx, c.rate, c.mox), (12, 48_000, false));
    }

    #[test]
    fn our_datagrams() {
        // The rounds per frame a program expects: 63, 36, 25, 19 (with 10 bytes over).
        assert_eq!([1, 2, 3, 4].map(per_frame), [63, 36, 25, 19]);
        for nrx in 1..=4 {
            let per = per_dgram(nrx);
            let rx: Vec<Vec<Complex32>> = (0..nrx)
                .map(|r| {
                    (0..per).map(|s| Complex32::new((s as f32 / per as f32) - 0.5, r as f32 / 8.0 - 0.3)).collect()
                })
                .collect();
            let views: Vec<&[Complex32]> = rx.iter().map(|v| v.as_slice()).collect();
            let mut e = Ep6::default();
            let st = Status {
                ptt: true,
                overload: true,
                underrun: true,
                temp: 0x0123,
                fwd: 0x0456,
                rev: 0x0789,
                current: 0x0ABC,
            };
            let (seq0, ..) = read_ep6(&e.dgram(&views, &st), nrx);
            let (seq1, cc, got) = read_ep6(&e.dgram(&views, &st), nrx);
            assert_eq!((seq0, seq1), (0, 1));
            for (a, b) in got.iter().zip(&rx) {
                assert_eq!(a.len(), b.len());
                for (x, y) in a.iter().zip(b) {
                    assert!((x - y).norm() < 1e-6, "{x} {y}");
                }
            }
            // Banks in turn (0, 1, 2, 0, ...: the second datagram's frames are banks 2 and 0), PTT in bit 0.
            assert_eq!(cc[0], [(2 << 3) | 1, 0x07, 0x89, 0x0A, 0xBC]);
            assert_eq!(cc[1], [1, 1, 0, 0x80, 74]);
        }
        // Full scale, and over it: clamped, never wrapped.
        let one = [Complex32::new(1.5, -1.5); 126];
        let d = Ep6::default().dgram(&[&one], &Status::default());
        assert_eq!(&d[16..22], &[0x7F, 0xFF, 0xFF, 0x80, 0x00, 0x01]);
    }
}
