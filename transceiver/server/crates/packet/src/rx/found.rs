//! The frames all demodulators got in a block, each once, and how, put as the original puts it (ProcessRXFrames).

use super::bits::How;

/// What a demodulator did in a block.
#[derive(Clone, Copy, Default)]
pub struct Marks {
    /// The best way it got a frame: 4 plain, 3 FX.25 or IL2P with corrections, 2 by memory, 1 with a bit turned over.
    pub best: u8,
}

impl Marks {
    pub fn got(&mut self, how: u8) {
        self.best = self.best.max(how);
    }
}

pub const PLAIN: u8 = 4;
pub const FEC: u8 = 3;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Ax25(How),
    Fx25,
    /// `bad`: its CRC was wrong.
    Il2p {
        corrected: u8,
        quality: Option<u8>,
        bad: bool,
    },
    /// Bytes put right, and how far off tune it was.
    Mpsk {
        corrected: usize,
        off: f32,
    },
}

pub struct Frame {
    /// As the original compares them: with the FCS.
    pub data: Vec<u8>,
    pub kind: Kind,
    /// The demodulators that got it, a bit each.
    by: u64,
    /// IL2P: some copy's CRC was right.
    sure: bool,
}

#[derive(Default)]
pub struct Found {
    pub frames: Vec<Frame>,
    /// Those of the block before.
    before: Vec<Frame>,
    /// The demodulator at work.
    pub by: u64,
}

impl Found {
    /// A frame, unless there's one like it from another demodulator. An IL2P frame with fewer corrections, or a right CRC
    /// for a wrong one, takes the other's place.
    pub fn add(&mut self, data: &[u8], kind: Kind) {
        let right = matches!(kind, Kind::Il2p { bad: false, .. });
        match self.frames.iter_mut().find(|f| f.data == data) {
            None => self.frames.push(Frame { data: data.to_vec(), kind, by: self.by, sure: right }),
            Some(f) => {
                f.by |= self.by;
                f.sure |= right;
                if let (Kind::Il2p { corrected: was, bad, .. }, Kind::Il2p { corrected, .. }) = (f.kind, kind)
                    && (bad && right || corrected < was)
                {
                    f.kind = kind;
                }
            }
        }
    }

    /// On to the next block. The original gives a frame twice if one demodulator ends it in one block and another in the
    /// next: this takes the second away. (A frame sent twice comes twice from the same demodulator.)
    pub fn next(&mut self) {
        std::mem::swap(&mut self.before, &mut self.frames);
        self.frames.clear();
    }

    /// Whether this frame of the block was given with the last one's.
    pub fn again(&self, f: &Frame) -> bool {
        self.before.iter().any(|b| b.data == f.data && b.by & f.by == 0)
    }
}

impl Frame {
    /// How it was got. A CRC that was right in one copy stays so: the frame is the same.
    pub fn kind(&self) -> Kind {
        match self.kind {
            Kind::Il2p { corrected, quality, .. } if self.sure => Kind::Il2p { corrected, quality, bad: false },
            kind => kind,
        }
    }
}

/// How a frame was got: "+-$][AX25 1700" (each demodulator from the lowest up: + plain, F corrected, # by memory, $ a bit
/// turned over, - not), before it the same for each pre-emphasis when there are several. `hz`: where the demodulators
/// that got it are, if there's more than one.
pub fn report(marks: &[Vec<Marks>], kind: Kind, hz: Option<f32>) -> String {
    let sign = |best: u8| b"-$#F+"[best as usize] as char;
    let best = |m: &mut dyn Iterator<Item = &Marks>| m.map(|m| m.best).max().unwrap_or(0);
    let mut out = String::new();
    if marks.len() > 1 {
        out.extend(marks.iter().map(|m| sign(best(&mut m.iter()))));
        out.push_str("][");
    }
    out.extend((0..marks[0].len()).map(|r| sign(best(&mut marks.iter().map(|m| &m[r])))));
    out.push_str("][");
    out.push_str(match kind {
        Kind::Ax25(How::Plain) => "AX25",
        Kind::Ax25(How::Memory) => "MEM AX25",
        Kind::Ax25(How::Single) => "SINGLE AX25",
        Kind::Fx25 => "FX25",
        Kind::Il2p { .. } => "IL2P",
        Kind::Mpsk { .. } => "MPSK",
    });
    if let Some(hz) = hz {
        out.push_str(&format!(" {hz:.0}"));
    }
    match kind {
        Kind::Il2p { corrected, quality, bad } => {
            if bad {
                out.push_str(" BADCRC");
            }
            if let Some(q) = quality {
                out.push_str(&format!("][Q{q}"));
            }
            if corrected > 0 {
                out.push_str(&format!("-{corrected}"));
            }
        }
        Kind::Mpsk { corrected, off } => out.push_str(&format!("][Err: {corrected} dF: {off:.1}")),
        _ => {}
    }
    out
}
