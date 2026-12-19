//! Text for the air: WSJT-X's lib/jtty/JttyTransmit.cpp (prepareTransmitText, nextTransmitTextSegment,
//! encodeTransmitText) and JttyUnicode.cpp's trimming, as UTF-16 units, the way WSJT-X sees text.
//!
//! A message is prepared (NUL and '~' to spaces, CR and LF kept as line breaks, anything outside the source alphabet
//! and a-z to '#'), split into lines, each line into segments of at most 80 characters broken at a space, and each
//! segment packed. The last segment of a line is packed again with its end-of-message flag when another line
//! follows or the message is final: so each line ends a message.

use crate::codec::{ALPHABET, Frame};
use crate::fec;
use crate::pack::{self, MESSAGE_LENGTH, Profile};

/// The characters text is sent in, at most (maxTransmitLength).
pub const MAX_TRANSMIT_LENGTH: usize = MESSAGE_LENGTH;

/// JttyUnicode's isSpace (QChar::isSpace for a UTF-16 unit).
pub fn is_space(c: u16) -> bool {
    c == 0x20
        || (0x09..=0x0D).contains(&c)
        || c == 0x85
        || c == 0xA0
        || c == 0x1680
        || (0x2000..=0x200A).contains(&c)
        || c == 0x2028
        || c == 0x2029
        || c == 0x202F
        || c == 0x205F
        || c == 0x3000
}

pub fn trimmed(t: &[u16]) -> &[u16] {
    let mut first = 0;
    let mut last = t.len();
    while first < last && is_space(t[first]) {
        first += 1;
    }
    while last > first && is_space(t[last - 1]) {
        last -= 1;
    }
    &t[first..last]
}

fn is_source_character(c: u16) -> bool {
    (c < 0x80 && ALPHABET.contains(&(c as u8))) || (b'a' as u16..=b'z' as u16).contains(&c)
}

/// prepareTransmitText: the text to send, and whether a character was replaced.
pub fn prepare(message: &str) -> (Vec<u16>, bool) {
    let mut out = Vec::with_capacity(message.len());
    let mut substituted = false;
    for c in message.encode_utf16() {
        if c == 0 || c == b'~' as u16 {
            out.push(b' ' as u16);
            substituted = true;
        } else if c == b'\n' as u16 || c == b'\r' as u16 {
            // A forced segment boundary, not a character; encode splits on it.
            out.push(b'\n' as u16);
        } else if is_source_character(c) {
            out.push(c);
        } else {
            out.push(b'#' as u16);
            substituted = true;
        }
    }
    (out, substituted)
}

/// nextTransmitTextSegment: the segment of `message` from `offset`, at most `maximum` (and 80) long, broken after
/// the last space that leaves some text before it when the next character isn't a space. (offset, length).
pub fn next_segment(message: &[u16], offset: usize, maximum: usize) -> (usize, usize) {
    let size = message.len();
    if offset >= size || maximum == 0 {
        return (0, 0);
    }
    let mut length = (size - offset).min(maximum).min(MAX_TRANSMIT_LENGTH);
    if offset + length < size && message[offset + length] != b' ' as u16 {
        for i in (1..length).rev() {
            if message[offset + i] == b' ' as u16 && !trimmed(&message[offset..offset + i]).is_empty() {
                length = i + 1;
                break;
            }
        }
    }
    (offset, length)
}

/// A segment encoded: the source characters it carries (offset into the prepared text, length), the text the
/// frames carry, the frames, their tones, each frame's start (0-based) in `text`, and whether its last frame ends
/// the message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub source_offset: usize,
    pub source_length: usize,
    pub source: String,
    pub text: String,
    pub frames: Vec<Frame>,
    pub tones: Vec<u8>,
    pub frame_starts: Vec<usize>,
    pub last: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Encoded {
    /// Nothing but spaces.
    Empty,
    /// A segment wouldn't encode (more than 16 frames after the RTTY Roundup respelling).
    Failed,
    Encoded {
        segments: Vec<Segment>,
        substituted: bool,
    },
}

fn latin1(t: &[u16]) -> Vec<u8> {
    t.iter().map(|&c| if c > 0xFF { b'?' } else { c as u8 }).collect()
}

fn string(t: &[u16]) -> String {
    String::from_utf16_lossy(t)
}

/// encodeOnce: the segment's text packed (padded to the 80-column field).
/// A segment's encoding: the text its frames carry, the frames, their tones, each frame's start in the text.
type Once = (String, Vec<Frame>, Vec<u8>, Vec<usize>);

fn encode_once(text: &[u16], profile: Profile, last: bool) -> Option<Once> {
    if text.len() > MAX_TRANSMIT_LENGTH {
        return None;
    }
    let mut field = latin1(text);
    field.resize(MAX_TRANSMIT_LENGTH, b' ');
    let p = pack::pack(&field, profile, last).ok()??;
    let tones = fec::tones(&p.frames);
    let starts = p.starts.iter().map(|s| s - 1).collect();
    Some((p.text.trim_end_matches(' ').to_string(), p.frames, tones, starts))
}

/// Whether a segment's last frame is five characters of text with no blank after them, its message going on: the next
/// frame's text would follow on with no space between (the encoder drops a segment's trailing spaces, and only call
/// and structured frames owe the receiver a separator). JttyTransmitHost.cpp's runsOn.
pub fn runs_on(s: &Segment) -> bool {
    let Some(&f) = s.frames.last() else { return false };
    let n32 = f >> 2;
    !s.last && n32 & 3 == 3 && (n32 >> 2) & 63 != 36
}

/// encodeTransmitText: `message` as segments; `is_final` ends its last line's message.
pub fn encode(message: &str, profile: Profile, is_final: bool) -> Encoded {
    let (prepared, substituted) = prepare(message);
    if trimmed(&prepared).is_empty() {
        return Encoded::Empty;
    }
    let lines: Vec<&[u16]> = prepared.split(|&c| c == b'\n' as u16).collect();
    let mut segments: Vec<Segment> = Vec::new();
    let mut line_offset = 0;
    for (index, line) in lines.iter().enumerate() {
        let line_start = segments.len();
        let mut offset = 0;
        while offset < line.len() {
            let (o, length) = next_segment(line, offset, MAX_TRANSMIT_LENGTH);
            let source = &line[o..o + length];
            if trimmed(source).is_empty() {
                offset += length;
                continue;
            }
            let Some((text, frames, tones, frame_starts)) = encode_once(source, profile, false) else {
                return Encoded::Failed;
            };
            segments.push(Segment {
                source_offset: line_offset + o,
                source_length: length,
                source: string(source),
                text,
                frames,
                tones,
                frame_starts,
                last: false,
            });
            offset += length;
        }
        line_offset += line.len() + 1;
        if segments.len() == line_start {
            continue;
        }
        if !(index + 1 < lines.len() || is_final) {
            continue;
        }
        let last = segments.last_mut().unwrap();
        let t: Vec<u16> = last.text.encode_utf16().collect();
        let Some((text, frames, tones, frame_starts)) = encode_once(&t, profile, true) else {
            return Encoded::Failed;
        };
        (last.text, last.frames, last.tones, last.frame_starts, last.last) = (text, frames, tones, frame_starts, true);
    }
    Encoded::Encoded { segments, substituted }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segments(e: Encoded) -> Vec<Segment> {
        match e {
            Encoded::Encoded { segments, .. } => segments,
            e => panic!("{e:?}"),
        }
    }

    #[test]
    fn a_full_frame_of_text_runs_on() {
        let s = segments(encode("HELLO ", Profile::Unknown, false));
        assert!(runs_on(&s[0]));
        // a blank in its fifth place, a structured frame, a message's end: no
        for t in ["HI ", "CQ K1ABC CQ ", "599 123 "] {
            assert!(!runs_on(&segments(encode(t, Profile::Unknown, false))[0]), "{t}");
        }
        assert!(!runs_on(&segments(encode("HELLO", Profile::Unknown, true))[0]));
    }
}
