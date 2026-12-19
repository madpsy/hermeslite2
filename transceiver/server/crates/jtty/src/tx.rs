//! A JTTY transmission as WSJT-X's sends it (widgets/mainwindow_jtty.cpp: execute_jtty_tx, enqueueJttySegments,
//! feedJttyTransmitQueue, execute_jtty_tones; Modulator/JttyTxStream and its PCM queue): each request's text encoded
//! at once (encodeTransmitText, the request's end-of-message flag on its last line), each segment its own waveform
//! (renderTransmitTones at 48 kHz, tone 0 at the Tx frequency then in force), the waveforms played back to back for
//! as long as the transmitter is keyed. The client decides what to send and when (live typing's commits, the filler,
//! PTT), from what this says is queued and gone, as WSJT-X's window does from its queue.
//!
//! Queued with nothing to play, it sends silence; ended, it stops once what's queued has gone. Silent for
//! [`DRY_LIMIT_S`] and not ended, it ends itself (the client has gone quiet).
//!
//! Two things WSJT-X's window gets wrong, it doesn't: a receiver keeps only 80 columns of a message, and WSJT-X's
//! window sends a long line, or a long over of live typing, as one message (the rest lost at every receiver, WSJT-X's
//! own too); and its encoding drops a segment's trailing spaces, so a slice ending on a full five-character frame of
//! text ("HELLO ") is followed by the next slice's first word with no space between ("HELLOWORLD"). So each request
//! is planned as WSJT-X's own headless transmit path plans text ([`crate::plan`]: the receiver's open message carried
//! from request to request, messages ended before they pass 80 columns), and a request whose message goes on and would
//! end on a full frame of text holds its tail back, from the last word before which it doesn't, to send at the head of
//! the next request (the next slice, the filler, the final text); so does a word not yet finished (WSJT-X flushes a
//! half-typed word after a pause, and a receiver can't tell its frame's padding from a space: "WORL D"). What's held
//! goes too if the queue runs dry, or at the end.

use crate::pack::Profile;
use crate::plan::{self, OpenMessage, Plan, Planned};
use crate::text;
use crate::wave::Renderer;
use std::collections::VecDeque;

/// WSJT-X's filler (JttyMessages.hpp jttyFillerText): what's sent when keyed with nothing typed.
pub const FILLER: &str = "<<<<<";
/// The most text one request takes (JttyTransmitHost's maxRequestText).
pub const MAX_REQUEST_TEXT: usize = 32767;
/// Silence for this long with nothing to send, and not ended: it ends itself.
pub const DRY_LIMIT_S: f64 = 10.0;
/// WSJT-X's refusal of a line that won't encode.
pub const ENCODING_FAILED: &str =
    "JTTY text not sent: a line does not fit in one message once encoded; shorten it and send again";

/// isJttyFillerText: nothing but '<' and spaces, and something.
pub fn is_filler(text: &str) -> bool {
    let t = text.trim();
    !t.is_empty() && t.chars().all(|c| c == '<' || c == ' ')
}

/// A segment queued: its waveform as it's made, and what's known of it for the progress.
struct Seg {
    render: Renderer,
    samples: u64,
    frames: usize,
    /// The characters its frames carry (WSJT-X's segment text) and where each frame's begin in them.
    chars: usize,
    frame_starts: Vec<usize>,
    /// The output sample its first went out at (None: not yet).
    started: Option<u64>,
}

struct Request {
    /// The text as given, in UTF-16 units as the client counts it.
    text: String,
    units: u32,
    segs: Vec<Seg>,
}

impl Request {
    /// Frames on the air by `air` (the output sample on the air now), and the fraction of its text they carry
    /// (jttyRequestFramesDone, jttyRequestSentFraction).
    fn progress(&self, air: u64, spf: u64) -> (usize, f64, bool) {
        let (mut frames, mut done, mut total, mut all) = (0usize, 0f64, 0usize, true);
        for s in &self.segs {
            total += s.chars;
            let Some(start) = s.started else {
                all = false;
                continue;
            };
            if air >= start + s.samples {
                frames += s.frames;
                done += s.chars as f64;
                continue;
            }
            all = false;
            if air <= start {
                continue;
            }
            let n = (s.frames as u64).min((air - start) / spf) as usize;
            if n == 0 {
                continue;
            }
            frames += n;
            done += if s.frame_starts.len() == s.frames {
                if n < s.frames { s.frame_starts[n] as f64 } else { s.chars as f64 }
            } else {
                s.chars as f64 * n as f64 / s.frames as f64
            };
        }
        (frames, if total > 0 { done / total as f64 } else { 0.0 }, all)
    }
}

pub struct Tx {
    rate: u32,
    f0: f32,
    profile: Profile,
    requests: VecDeque<Request>,
    /// The request and segment playing (indices into `requests`), past the ones done.
    play: (usize, usize),
    /// Requests wholly on the air, folded: their text, units and frames.
    aired_text: String,
    aired_units: u32,
    aired_frames: u32,
    out: u64,
    lag: u64,
    dry: u64,
    ended: bool,
    finished: bool,
    /// Text taken and held back, to go at the head of the next request.
    carry: String,
    /// The receiver's message as what's queued leaves it.
    open: OpenMessage,
}

impl Tx {
    pub fn new(f0_hz: f32, rate: u32, profile: Profile) -> Tx {
        Tx {
            rate,
            f0: f0_hz,
            profile,
            requests: VecDeque::new(),
            play: (0, 0),
            aired_text: String::new(),
            aired_units: 0,
            aired_frames: 0,
            out: 0,
            lag: 0,
            dry: 0,
            ended: false,
            finished: false,
            carry: String::new(),
            open: OpenMessage::default(),
        }
    }

    /// The Tx frequency for what's sent from now on (WSJT-X takes it as each request is encoded).
    pub fn set_f0(&mut self, f0_hz: f32) {
        self.f0 = f0_hz;
    }

    pub fn f0(&self) -> f32 {
        self.f0
    }

    fn spf(&self) -> u64 {
        crate::samples_per_frame(self.rate) as u64
    }

    /// execute_jtty_tx: `text` encoded, its last line ending its message if `is_final`, and queued (what was held back
    /// first, and its own tail held back if it would run on into the next); the frames queued now, or why not (nothing
    /// but spaces: "", sent nothing; a line that won't encode: [`ENCODING_FAILED`]).
    pub fn push(&mut self, text: &str, is_final: bool) -> Result<usize, String> {
        if self.ended {
            return Err("the transmission is ending".into());
        }
        if text.encode_utf16().count() > MAX_REQUEST_TEXT {
            return Err(format!("JTTY text not sent: more than {MAX_REQUEST_TEXT} characters at once"));
        }
        let whole = format!("{}{text}", self.carry);
        // (the filler is never held: it's what keeps the transmitter going)
        let hold = !is_final && !is_filler(text);
        let mut open = self.open;
        let segments = match plan::plan(&whole, self.profile, is_final, &mut open) {
            Plan::Empty => {
                // (spaces after a held word are its separator: kept with it)
                self.carry = if hold { whole } else { String::new() };
                return Err(String::new());
            }
            Plan::Failed => return Err(ENCODING_FAILED.into()),
            Plan::Planned { segments, .. } => segments,
        };
        self.dry = 0;
        // (held: a last word that would run on into the next, or one not yet finished, whose frame's padding would
        // split it from the rest at the receiver)
        let unfinished = !whole.ends_with(char::is_whitespace);
        if !hold || !(unfinished || segments.last().is_some_and(|p| text::runs_on(&p.segment))) {
            self.carry.clear();
            self.open = open;
            return Ok(self.queue(whole, segments));
        }
        // Held back from the last word (of its last line) before which it doesn't run on; all of it, if none.
        let line_start = whole.rfind('\n').map_or(0, |i| i + 1);
        let cuts = whole
            .char_indices()
            .filter(|&(i, c)| c == ' ' && i + 1 > line_start && i + 1 < whole.len())
            .map(|(i, _)| i + 1);
        let cuts: Vec<usize> = cuts.collect();
        for &p in cuts.iter().rev() {
            let mut open = self.open;
            match plan::plan(&whole[..p], self.profile, false, &mut open) {
                Plan::Planned { segments, .. } if !segments.last().is_some_and(|p| text::runs_on(&p.segment)) => {
                    self.carry = whole[p..].to_string();
                    self.open = open;
                    return Ok(self.queue(whole[..p].to_string(), segments));
                }
                Plan::Empty => break,
                _ => {}
            }
        }
        self.carry = whole;
        Ok(0)
    }

    /// What's held back, sent (its message ending if `is_final`).
    fn flush(&mut self, is_final: bool) {
        let c = std::mem::take(&mut self.carry);
        let mut open = self.open;
        if let Plan::Planned { segments, .. } = plan::plan(&c, self.profile, is_final, &mut open) {
            self.open = open;
            self.queue(c, segments);
        }
    }

    /// A request's segments queued; its frames.
    fn queue(&mut self, text: String, segments: Vec<Planned>) -> usize {
        let nsps = crate::samples_per_symbol(self.rate);
        let segs: Vec<Seg> = segments
            .iter()
            .map(|p| {
                let s = &p.segment;
                let render = Renderer::new(&s.tones, nsps, self.f0, self.rate as f32);
                Seg {
                    samples: render.len() as u64,
                    render,
                    frames: s.frames.len(),
                    chars: s.text.encode_utf16().count(),
                    frame_starts: s.frame_starts.clone(),
                    started: None,
                }
            })
            .collect();
        let frames = segs.iter().map(|s| s.frames).sum();
        let units = text.encode_utf16().count() as u32;
        self.requests.push_back(Request { text, units, segs });
        frames
    }

    /// No more requests: it stops once what's queued has gone.
    pub fn end(&mut self) {
        if !self.ended && !self.carry.trim().is_empty() {
            self.flush(true);
        }
        self.ended = true;
    }

    pub fn is_ended(&self) -> bool {
        self.ended
    }

    /// Ended and everything sent (or it ended itself).
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// How far it is ahead of the air (samples): for what it says has gone.
    pub fn set_lag(&mut self, samples: u64) {
        self.lag = samples;
    }

    /// The samples queued that haven't been made yet (WSJT-X's queued_samples).
    pub fn queued_samples(&self) -> u64 {
        let (r0, s0) = self.play;
        let mut n = 0u64;
        for (i, r) in self.requests.iter().enumerate().skip(r0) {
            for (j, s) in r.segs.iter().enumerate() {
                if i == r0 && j < s0 {
                    continue;
                }
                n += s.render.remaining() as u64;
            }
        }
        n
    }

    /// Characters taken, all told (UTF-16 units of the requests' texts).
    pub fn accepted(&self) -> u32 {
        self.aired_units + self.requests.iter().map(|r| r.units).sum::<u32>() + self.carry.encode_utf16().count() as u32
    }

    fn air(&self) -> u64 {
        self.out.saturating_sub(self.lag)
    }

    /// Characters on the air (each request's share by its frames on the air, as WSJT-X paints its sent text).
    pub fn sent(&self) -> u32 {
        let (air, spf) = (self.air(), self.spf());
        let mut n = self.aired_units;
        for r in &self.requests {
            let (_, fraction, _) = r.progress(air, spf);
            n += ((r.units as f64 * fraction).round() as u32).min(r.units);
        }
        n
    }

    /// Text's frames on the air, and taken: the filler's not counted (WSJT-X's "Frames: sent/total" counts the text
    /// committed, never the filler).
    pub fn frames(&self) -> (u32, u32) {
        let (air, spf) = (self.air(), self.spf());
        let mut sent = self.aired_frames;
        let mut total = self.aired_frames;
        for r in self.requests.iter().filter(|r| !is_filler(&r.text)) {
            sent += r.progress(air, spf).0 as u32;
            total += r.segs.iter().map(|s| s.frames as u32).sum::<u32>();
        }
        (sent, total)
    }

    /// The text that has gone (the TX log's): the requests' text, as far as it has.
    pub fn text(&self) -> String {
        let (air, spf) = (self.air(), self.spf());
        let mut t = self.aired_text.clone();
        for r in &self.requests {
            let (_, fraction, _) = r.progress(air, spf);
            let n = ((r.units as f64 * fraction).round() as usize).min(r.units as usize);
            let units: Vec<u16> = r.text.encode_utf16().take(n).collect();
            t.push_str(&String::from_utf16_lossy(&units));
        }
        t
    }

    /// Requests wholly on the air are folded away.
    fn fold(&mut self) {
        let (air, spf) = (self.air(), self.spf());
        while self.play.0 > 0 {
            let r = &self.requests[0];
            let (frames, _, all) = r.progress(air, spf);
            if !all {
                break;
            }
            self.aired_text.push_str(&r.text);
            self.aired_units += r.units;
            if !is_filler(&r.text) {
                self.aired_frames += frames as u32;
            }
            self.requests.pop_front();
            self.play.0 -= 1;
        }
    }

    /// Up to `out.len()` samples (48 kHz, peak 1); fewer: it has ended (after them).
    pub fn fill(&mut self, out: &mut [f32]) -> usize {
        let mut n = 0;
        while n < out.len() {
            let (ri, si) = self.play;
            if ri < self.requests.len() {
                let now = self.out;
                if si >= self.requests[ri].segs.len() {
                    self.play = (ri + 1, 0);
                    continue;
                }
                let s = &mut self.requests[ri].segs[si];
                s.started.get_or_insert(now);
                let k = s.render.fill(&mut out[n..]);
                n += k;
                self.out += k as u64;
                if s.render.remaining() == 0 {
                    self.play = (ri, si + 1);
                }
                self.dry = 0;
                continue;
            }
            if self.ended {
                self.finished = true;
                break;
            }
            if !self.carry.trim().is_empty() {
                // dry with text held back: it goes now
                self.flush(false);
                continue;
            }
            let k = out.len() - n;
            out[n..].fill(0.0);
            n += k;
            self.out += k as u64;
            self.dry += k as u64;
            if self.dry as f64 >= DRY_LIMIT_S * self.rate as f64 {
                self.end();
            }
        }
        self.fold();
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::Encoded;

    const RATE: u32 = 48_000;

    fn spf() -> usize {
        crate::samples_per_frame(RATE)
    }

    fn pull(tx: &mut Tx, n: usize) -> Vec<f32> {
        let mut v = vec![0f32; n];
        let k = tx.fill(&mut v);
        v.truncate(k);
        v
    }

    #[test]
    fn segments_go_back_to_back_each_its_own_waveform() {
        let mut tx = Tx::new(1500.0, RATE, Profile::Unknown);
        assert_eq!(tx.push("CQ K1ABC CQ ", false), Ok(1));
        assert_eq!(tx.push("HELLO WORLD", true), Ok(3));
        assert_eq!(tx.queued_samples(), 4 * spf() as u64);
        tx.end();
        let mut got = Vec::new();
        loop {
            let v = pull(&mut tx, 7777);
            got.extend_from_slice(&v);
            if v.len() < 7777 {
                break;
            }
        }
        assert!(tx.is_finished());
        let mut want = Vec::new();
        for (t, f) in [("CQ K1ABC CQ ", false), ("HELLO WORLD", true)] {
            let Encoded::Encoded { segments, .. } = text::encode(t, Profile::Unknown, f) else { panic!() };
            for s in segments {
                want.extend(crate::wave(&s.tones, 1500.0, RATE));
            }
        }
        assert_eq!(got, want);
        assert_eq!(tx.frames(), (4, 4));
        assert_eq!(tx.sent(), tx.accepted());
        assert_eq!(tx.text(), "CQ K1ABC CQ HELLO WORLD");
    }

    #[test]
    fn progress_follows_the_air_a_frame_at_a_time() {
        let mut tx = Tx::new(1000.0, RATE, Profile::Unknown);
        tx.push("ABCDEFGHIJKLMNO", true).unwrap(); // three TEXT5 frames
        tx.set_lag(1000);
        pull(&mut tx, spf());
        // one frame made, but 1000 samples of it not yet on the air
        assert_eq!((tx.frames(), tx.sent()), ((0, 3), 0));
        pull(&mut tx, 1000);
        assert_eq!((tx.frames(), tx.sent(), tx.text().as_str()), ((1, 3), 5, "ABCDE"));
        assert_eq!(tx.queued_samples(), 2 * spf() as u64 - 1000);
        pull(&mut tx, 2 * spf());
        assert_eq!((tx.frames(), tx.sent()), ((3, 3), 15));
        // dry: silence, still going
        let v = pull(&mut tx, 4800);
        assert_eq!(v.len(), 4800);
        assert!(v.iter().all(|&s| s == 0.0) && !tx.is_finished());
    }

    fn drain(tx: &mut Tx) {
        while pull(tx, 9600).len() == 9600 {}
    }

    /// Slices of live typing that would run on hold their tail back to the next; what they send never runs on.
    #[test]
    fn a_slice_that_would_run_on_waits_for_the_next() {
        let mut tx = Tx::new(1500.0, RATE, Profile::Unknown);
        // "HELLO " would end on a full frame: held whole
        assert_eq!(tx.push("HELLO ", false), Ok(0));
        assert_eq!((tx.accepted(), tx.queued_samples()), (6, 0));
        // with the next it doesn't ("HELLO", " WORL", "D"): all of it goes
        assert_eq!(tx.push("WORLD ", false), Ok(3));
        assert_eq!(tx.carry, "");
        assert_eq!(tx.push("THIS IS ", false), Ok(2));
        // "ABCD ", "FGHIJ" runs on: held back from "FGHIJ", "ABCD " going (its blank its separator)
        assert_eq!(tx.push("ABCD FGHIJ ", false), Ok(1));
        assert_eq!(tx.carry, "FGHIJ ");
        // the final takes what's held
        assert_eq!(tx.push("NOW", true), Ok(2));
        assert_eq!((tx.carry.as_str(), tx.accepted()), ("", 34));
        tx.end();
        drain(&mut tx);
        assert_eq!(tx.text(), "HELLO WORLD THIS IS ABCD FGHIJ NOW");
        for r in &tx.requests {
            assert!(r.segs.iter().all(|s| s.started.is_some()));
        }
    }

    #[test]
    fn a_word_not_yet_finished_waits_for_the_rest() {
        let mut tx = Tx::new(1500.0, RATE, Profile::Unknown);
        // "M9" unfinished; "CQ DE" fills a frame and would run on: held back from "DE"
        assert_eq!(tx.push("CQ DE M9", false), Ok(1));
        assert_eq!(tx.carry, "DE M9");
        assert_eq!(tx.push("PSY ", false), Ok(2));
        assert_eq!(tx.carry, "");
        // a slice ending part way through a word whose head runs on: held back to before it
        assert_eq!(tx.push("ABCD EFGHI JK", false), Ok(1));
        assert_eq!(tx.carry, "EFGHI JK");
    }

    #[test]
    fn what_is_held_goes_with_the_filler_when_dry_and_at_the_end() {
        let mut tx = Tx::new(1500.0, RATE, Profile::Unknown);
        assert_eq!(tx.push("HELLO ", false), Ok(0));
        // the filler is never held, and takes what was ("HELLO", " <<<<", "<")
        assert_eq!(tx.push(FILLER, false), Ok(3));
        assert_eq!(tx.carry, "");
        let q = tx.queued_samples() as usize;
        assert_eq!(pull(&mut tx, q).len(), q);
        assert_eq!(tx.push("HELLO ", false), Ok(0));
        // dry with it held: it goes
        let v = pull(&mut tx, spf());
        assert!(v.iter().any(|&s| s != 0.0) && tx.carry.is_empty());
        let q = tx.queued_samples() as usize;
        pull(&mut tx, q);
        assert_eq!(tx.push("ABCDE ", false), Ok(0));
        // at the end it goes, ending its message
        tx.end();
        let last = tx.requests.back().unwrap();
        assert_eq!(last.text, "ABCDE ");
        drain(&mut tx);
        assert!(tx.is_finished());
        assert_eq!(tx.text(), "HELLO <<<<<HELLO ABCDE ");
    }

    #[test]
    fn the_filler_s_frames_are_not_counted() {
        let mut tx = Tx::new(1500.0, RATE, Profile::Unknown);
        assert_eq!(tx.push(FILLER, false), Ok(1));
        let n = tx.push("CQ CQ ", false).unwrap() as u32;
        assert!(n > 0);
        assert_eq!(tx.frames(), (0, n));
        // (drained: what was held went when it ran dry, and the filler still isn't counted)
        drain(&mut tx);
        let (sent, total) = tx.frames();
        assert!(sent == total && total >= n && total <= n + 1, "{sent} {total} {n}");
        assert_eq!(tx.sent(), tx.accepted());
    }

    #[test]
    fn refusals() {
        let mut tx = Tx::new(1500.0, RATE, Profile::Unknown);
        assert_eq!(tx.push("   ", false), Err(String::new()));
        assert!(tx.push(&"X".repeat(MAX_REQUEST_TEXT + 1), false).is_err());
        let mut rtty = Tx::new(1500.0, RATE, Profile::RttyRoundup);
        // RTTY Roundup's respelling makes this 81 characters: too long for a message, it goes in two (WSJT-X's window
        // refuses it; its planner, which this goes by, refuses only a message handed over nearly full, which it never
        // leaves one)
        let long = format!("{} 599 5", "A".repeat(73));
        assert_eq!(rtty.push(&long, true), Ok(16));
        assert_eq!(rtty.requests[0].segs.len(), 2);
        tx.end();
        assert!(tx.push("HI", true).is_err());
        assert!(is_filler(FILLER) && is_filler(" << ") && !is_filler("") && !is_filler("<A"));
    }

    #[test]
    fn it_ends_itself_after_the_dry_limit() {
        let mut tx = Tx::new(1500.0, RATE, Profile::Unknown);
        let limit = (DRY_LIMIT_S * RATE as f64) as usize;
        assert_eq!(pull(&mut tx, limit - 1).len(), limit - 1);
        tx.push("HI", false).unwrap(); // something to send: the wait starts again
        assert_eq!(pull(&mut tx, spf()).len(), spf());
        assert_eq!(pull(&mut tx, limit).len(), limit);
        assert!(tx.is_ended() && !tx.is_finished());
        assert_eq!(pull(&mut tx, 10).len(), 0);
        assert!(tx.is_finished());
    }

    #[test]
    fn a_new_frequency_takes_the_next_request() {
        let mut tx = Tx::new(1500.0, RATE, Profile::Unknown);
        tx.push("AAAAA", true).unwrap();
        tx.set_f0(1650.0);
        tx.push("BBBBB", true).unwrap();
        let v = pull(&mut tx, 2 * spf());
        let tones = |t: &str| {
            let Encoded::Encoded { segments, .. } = text::encode(t, Profile::Unknown, true) else { panic!() };
            segments[0].tones.clone()
        };
        assert_eq!(&v[..spf()], &crate::wave(&tones("AAAAA"), 1500.0, RATE)[..]);
        assert_eq!(&v[spf()..], &crate::wave(&tones("BBBBB"), 1650.0, RATE)[..]);
    }

    /// Random live typing as the page sends it (whole words, half words after a pause, the filler when the queue runs
    /// low, a final at the end or not), pulled in random sizes: nothing taken is lost, added or reordered; text is
    /// never held while the transmitter is silent; what's said to be on the air never runs backwards nor past what was
    /// taken; it ends within what was queued once ended; done, everything taken has gone.
    #[test]
    fn random_live_typing_loses_nothing_and_never_holds_text_through_silence() {
        const WORDS: [&str; 16] = [
            "CQ", "DE", "M9PSY", "K1ABC", "TNX", "FER", "CALL", "UR", "599", "NAME", "NATHAN", "QTH", "HELLO", "WORLD",
            "73", "123",
        ];
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut rnd = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let norm = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
        for case in 0..400 {
            let mut tx = Tx::new(1500.0, RATE, Profile::Unknown);
            let lag = if case % 2 == 0 { 0 } else { rnd(9601) };
            tx.set_lag(lag);
            let mut pushed = String::new();
            let mut said = 0u32;
            let steps = 5 + rnd(40);
            for _ in 0..steps {
                let text = match rnd(10) {
                    0..=4 => format!("{} ", WORDS[rnd(16) as usize]),
                    5 => {
                        let w = WORDS[rnd(16) as usize];
                        w[..1 + rnd(w.len() as u64) as usize].to_string()
                    }
                    6 => format!("{} {} ", WORDS[rnd(16) as usize], WORDS[rnd(16) as usize]),
                    7 if tx.queued_samples() < spf() as u64 => FILLER.to_string(),
                    _ => String::new(),
                };
                if !text.is_empty() {
                    if let Err(e) = tx.push(&text, false) {
                        assert!(e.is_empty(), "case {case}: {e}");
                    }
                    pushed.push_str(&text);
                }
                let n = 480 + rnd(20_000) as usize;
                let v = pull(&mut tx, n);
                assert_eq!(v.len(), n, "case {case}: ended while typing");
                if tx.dry > 0 {
                    assert!(tx.carry.trim().is_empty(), "case {case}: {:?} held through silence", tx.carry);
                }
                let s = tx.sent();
                assert!(s >= said && s <= tx.accepted(), "case {case}: sent {s} after {said}, of {}", tx.accepted());
                said = s;
                let (fs, ft) = tx.frames();
                assert!(fs <= ft, "case {case}: frames {fs}/{ft}");
            }
            if rnd(2) == 0 {
                let w = format!("{} {}", WORDS[rnd(16) as usize], WORDS[rnd(16) as usize]);
                tx.push(&w, true).unwrap();
                pushed.push_str(&w);
            }
            tx.end();
            let queued = tx.queued_samples() as usize;
            let mut pulled = 0;
            loop {
                let k = pull(&mut tx, 4800).len();
                pulled += k;
                if k < 4800 {
                    break;
                }
                assert!(
                    pulled <= queued + 4800,
                    "case {case}: still going {pulled} samples after the end ({queued} queued)"
                );
            }
            assert!(tx.is_finished(), "case {case}");
            if lag == 0 {
                assert_eq!(norm(&tx.text()), norm(&pushed), "case {case}");
                assert_eq!(tx.sent(), tx.accepted(), "case {case}");
            }
        }
    }
}
