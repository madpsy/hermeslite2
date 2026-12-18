//! Text planned so no receiver loses any of it: WSJT-X 3.3.0-beta13's lib/streaming_jtty_width.f90 (how wide a
//! receiver's message grows, frame by frame) and lib/jtty/JttyTransmitHost.cpp's planTransmitText, step for step.
//!
//! A receiver keeps the first 80 columns of a message and drops the rest without notice (jtty_mdecode.f90). WSJT-X's
//! window sends a line as one message however long it is, and live typing's slices all continue one message; its
//! headless transmit path plans text instead, carrying the receiver's open message from one request to the next: a
//! segment that would pass the 80 columns is cut shorter at a word and ends its message, the line going on in a new
//! one; 599 stays with the token after it; a segment whose last word ends on a full frame of text, the line going on,
//! ends its message (the next word would follow with no space); and a request leaving its message open with fewer than
//! 21 columns to spare ends it.

use crate::codec::{ATOM_TEXT5, Frame, render, unpack_atom};
use crate::pack::{self, MESSAGE_LENGTH, Profile};
use crate::text::{MAX_TRANSMIT_LENGTH, Segment, next_segment, prepare, trimmed};

/// The columns a receiver keeps of a message.
pub const RECEIVER_COLUMNS: i32 = 80;
/// A request leaving its message open leaves at least this many of them (the next request's first frame takes at most
/// nineteen: five for a pause of one or two frame periods, fourteen for the widest frame).
pub const OPEN_RESERVE: i32 = 21;

/// The receiver's message in progress: its columns (with no 80-column cut), and whether its last frame owes a blank
/// column. Both zero: none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OpenMessage {
    pub columns: i32,
    pub separator: bool,
}

impl OpenMessage {
    pub fn fresh(&self) -> bool {
        self.columns == 0 && !self.separator
    }
}

fn len_trim(s: &str) -> usize {
    s.trim_end_matches(' ').len()
}

/// jtty_message_append: `frame` appended as the receiver does a frame period after the one before (`gap` false) or
/// after one or two periods of silence (`gap`, which a fresh message ignores); false, unchanged, for a frame the
/// receiver drops.
pub fn append(state: &mut OpenMessage, frame: Frame, gap: bool) -> bool {
    let Some((atom, _)) = unpack_atom(frame) else { return false };
    let Some(rendered) = render(&atom) else { return false };
    let structured = atom.kind != ATOM_TEXT5;
    let n = if structured { len_trim(&rendered) as i32 } else { 5 };
    if state.fresh() {
        state.columns = n;
        // (rendered(1:4) of Fortran's blank-padded rendering: "599" alone counts too)
        if structured && format!("{rendered:<4}").starts_with("599 ") {
            state.columns = n + 1;
        }
    } else if gap {
        // Only a TEXT5 frame can start with a blank, its ~.
        state.columns += 5 + n;
        if !structured && rendered.starts_with(' ') {
            state.columns -= 1;
        }
    } else {
        state.columns += n;
        if state.separator {
            state.columns += 1;
        }
    }
    state.separator = structured;
    true
}

/// jtty_message_width_c (widthAfter): `open` after `frames` reach the receiver, the first counted as the wider of
/// following on and following a pause if `after_pause`; None if the receiver would drop one.
pub fn width_after(open: OpenMessage, frames: &[Frame], after_pause: bool) -> Option<OpenMessage> {
    let mut state = open;
    for (i, &f) in frames.iter().enumerate() {
        let mut paused = state;
        let ok = append(&mut state, f, false);
        if i == 0 && after_pause && append(&mut paused, f, true) {
            state.columns = state.columns.max(paused.columns);
        }
        if !ok {
            return None;
        }
    }
    Some(state)
}

/// A segment planned: the characters of the prepared text it carries (offset, length), and its encoding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Planned {
    pub source_offset: usize,
    pub source_length: usize,
    pub segment: Segment,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    Empty,
    Failed,
    Planned { segments: Vec<Planned>, substituted: bool },
}

fn latin1(t: &[u16]) -> Vec<u8> {
    t.iter().map(|&c| if c > 0xFF { b'?' } else { c as u8 }).collect()
}

/// encodePiece: `text` (at most 80 prepared characters) encoded as encodeTransmitText encodes a segment, and whether
/// its last frame runs on (five characters of text, the fifth not a blank); None if it doesn't encode.
fn encode_piece(text: &[u16], profile: Profile, is_final: bool) -> Option<(Segment, bool)> {
    if text.len() > MAX_TRANSMIT_LENGTH {
        return None;
    }
    let mut field = latin1(text);
    field.resize(MESSAGE_LENGTH, b' ');
    let p = pack::pack(&field, profile, is_final).ok()??;
    let tones = crate::fec::tones(&p.frames);
    let last = *p.frames.last().unwrap();
    let n32 = last >> 2;
    let runs_on = n32 & 3 == 3 && (n32 >> 2) & 63 != 36;
    let carried: String = p.text.trim_end_matches(' ').to_string();
    let segment = Segment {
        source_offset: 0,
        source_length: 0,
        source: String::new(),
        text: String::from_utf16_lossy(trimmed(&carried.encode_utf16().collect::<Vec<u16>>())),
        frame_starts: p.starts.iter().map(|s| s - 1).collect(),
        frames: p.frames,
        tones,
        last: is_final,
    };
    Some((segment, runs_on))
}

/// ends599: whether the text's last word is 599, which stays with the token after it.
fn ends599(text: &[u16]) -> bool {
    let t = trimmed(text);
    let word = match t.iter().rposition(|&c| c == b' ' as u16) {
        None => t,
        Some(i) => &t[i + 1..],
    };
    word == "599".encode_utf16().collect::<Vec<u16>>().as_slice()
}

const SPACE: u16 = b' ' as u16;

/// planTransmitText: `message` as encodeTransmitText sends it (lines; segments of at most 80 characters cut at word
/// boundaries; the last of a line ending its message unless it is the text's last and `is_final` is false),
/// continuing `open` and keeping every message within a receiver's 80 columns; `open` is the receiver's message
/// after it.
pub fn plan(message: &str, profile: Profile, is_final: bool, open: &mut OpenMessage) -> Plan {
    let (prepared, substituted) = prepare(message);
    if trimmed(&prepared).is_empty() {
        return Plan::Empty;
    }
    // The first frame of a text that continues a message may follow a pause.
    let continues = !open.fresh();
    let mut result: Vec<Planned> = Vec::new();
    let mut encoded_texts: Vec<Vec<u16>> = Vec::new();
    let lines: Vec<&[u16]> = prepared.split(|&c| c == b'\n' as u16).collect();
    let mut line_offset = 0usize;
    for (line_index, line) in lines.iter().enumerate() {
        let line = *line;
        let line_size = line.len();
        let mut line_end = line_size; // past its last character that is not a blank
        while line_end > 0 && line[line_end - 1] == SPACE {
            line_end -= 1;
        }
        let ends_message = line_index + 1 < lines.len() || is_final;
        let mut offset = 0usize;
        while offset < line_size {
            let (_, source_length) = next_segment(line, offset, MAX_TRANSMIT_LENGTH);
            if trimmed(&line[offset..offset + source_length]).is_empty() {
                offset += source_length;
                continue;
            }
            let rest_blank = |length: usize| offset + length >= line_end;
            // 599 stays with the token after it when the two fit one segment.
            let boundary = |length: usize| -> bool {
                if rest_blank(length) || !ends599(&line[offset..offset + length]) {
                    return true;
                }
                let mut last = offset + length - 1; // the 599's last character
                while line[last] == SPACE {
                    last -= 1;
                }
                let mut start = offset + length;
                while start < line_size && line[start] == SPACE {
                    start += 1;
                }
                let token_end = line[start..].iter().position(|&c| c == SPACE).map_or(line_size, |p| start + p);
                token_end as i64 - (last as i64 - 2) > MAX_TRANSMIT_LENGTH as i64
            };
            // The longest prefix shorter than length that ends after a space.
            let shorter = |length: usize| -> usize {
                for n in (1..length).rev() {
                    if line[offset + n - 1] == SPACE && !trimmed(&line[offset..offset + n]).is_empty() && boundary(n) {
                        return n;
                    }
                }
                0
            };
            let mut length = source_length;
            if !boundary(length) && shorter(length) > 0 {
                length = shorter(length);
            }
            let full_length = length;

            let mut cut_ends = false; // a cut made here ends the message
            let mut by_character = false;
            let (segment, after);
            loop {
                let is_end = cut_ends || (rest_blank(length) && ends_message);
                let first = continues && result.is_empty();
                let fits = encode_piece(&line[offset..offset + length], profile, is_end).and_then(|(seg, runs_on)| {
                    let a = width_after(*open, &seg.frames, first)?;
                    (a.columns <= RECEIVER_COLUMNS).then_some((seg, runs_on, a))
                });
                if let Some((seg, runs_on, a)) = fits {
                    let done = is_end
                        || !runs_on
                        || rest_blank(length)
                        || (line[offset + length - 1] != SPACE && line[offset + length] != SPACE);
                    if done {
                        (segment, after) = (seg, a);
                        break;
                    }
                    cut_ends = true;
                    continue;
                }
                if !by_character && shorter(length) > 0 {
                    length = shorter(length);
                    cut_ends = true;
                    continue;
                }
                if !by_character && !open.fresh() && !result.is_empty() {
                    // End this text's open message at the segment before.
                    let previous = result.last_mut().unwrap();
                    let Some((mut seg, _)) = encode_piece(encoded_texts.last().unwrap(), profile, true) else {
                        return Plan::Failed;
                    };
                    (seg.source_offset, seg.source_length, seg.source) = (
                        previous.segment.source_offset,
                        previous.segment.source_length,
                        std::mem::take(&mut previous.segment.source),
                    );
                    previous.segment = seg;
                    *open = OpenMessage::default();
                    length = full_length;
                    cut_ends = false;
                    continue;
                }
                // One word too wide for what is left: cut it where it fits.
                if !by_character {
                    by_character = true;
                    cut_ends = true;
                }
                length -= 1;
                if length == 0 {
                    return Plan::Failed;
                }
            }
            let source = &line[offset..offset + length];
            let mut segment = segment;
            segment.source_offset = line_offset + offset;
            segment.source_length = length;
            segment.source = String::from_utf16_lossy(source);
            let last = segment.last;
            result.push(Planned { source_offset: line_offset + offset, source_length: length, segment });
            encoded_texts.push(source.to_vec());
            *open = if last { OpenMessage::default() } else { after };
            offset += length;
        }
        line_offset += line_size + 1;
    }
    if let Some(last) = result.last_mut()
        && !last.segment.last
        && RECEIVER_COLUMNS - open.columns < OPEN_RESERVE
    {
        let Some((mut seg, _)) = encode_piece(encoded_texts.last().unwrap(), profile, true) else {
            return Plan::Failed;
        };
        (seg.source_offset, seg.source_length, seg.source) =
            (last.segment.source_offset, last.segment.source_length, last.segment.source.clone());
        last.segment = seg;
        *open = OpenMessage::default();
    }
    if result.is_empty() {
        return Plan::Empty;
    }
    Plan::Planned { segments: result, substituted }
}
