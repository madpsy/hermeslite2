//! The spectrum websocket, `/ws/user-spectrum`: a receiver's spectrum for a waterfall, binary8 frames of protocol
//! version 2 (a full frame of 8-bit codes with its scale, then deltas under a change mask, numbered, with a keyframe
//! at least every 50 frames), and gzipped JSON control messages. Ported from the server's
//! `user_spectrum_websocket.go` and `user_spectrum_v2.go` and the reference clients' frame decoder.

use crate::Error;
use crate::admit::first_line;
use crate::stream::{connect_socket, escape, read_error, set_read_timeout, ws_base};
use serde_json::{Value, json};
use std::io::Read;
use std::net::TcpStream;
use std::time::Duration;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

/// The spectrum protocol version asked for. A server too old for it sends version 1 binary8 frames, which are still
/// read.
pub const SPECTRUM_VERSION: u32 = 2;
/// The narrowest bin the server makes, in Hz.
pub const MIN_BIN_BW_HZ: f64 = 0.5;
/// The fewest bins: past the narrowest bin, a deeper zoom takes bins away, down to this.
pub const MIN_BIN_COUNT: u32 = 256;
/// The widest `set_rate` divisor (one frame in eight).
pub const MAX_RATE_DIVISOR: u32 = 8;

/// Above this a zoom out gives back bins a deep zoom took (the server's `maxBinBWForRestore`).
const RESTORE_BIN_BW_HZ: f64 = 200.0;
const V1_HEADER: usize = 22;
const V2_HEADER: usize = 24;
const V1_FULL: u8 = 0x03;
const V1_DELTA: u8 = 0x04;
const V2_FULL: u8 = 0x05;
const V2_DELTA: u8 = 0x06;
/// A control message is a few hundred bytes; this only stops a bad one from filling memory.
const MAX_CONTROL: u64 = 1 << 20;

/// The view the server says it is sending: its `config` message, after every connect, zoom, pan, rate change and
/// status request.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpectrumConfig {
    /// The centre, after the server kept the whole view inside the receiver's range.
    pub center_hz: u64,
    pub bin_count: u32,
    /// After the server's snapping (`zoom_geometry`).
    pub bin_bw_hz: f64,
    /// `bin_count` × `bin_bw_hz`.
    pub total_bw_hz: f64,
    /// The instance's full view: its bin count and the bin width that spans its whole range (0 from a server
    /// older than these fields).
    pub default_bin_count: u32,
    pub default_bin_bw_hz: f64,
    /// The server's name for this spectrum session (not the user session id).
    pub session_id: String,
}

impl From<SpectrumConfig> for SpectrumEvent {
    fn from(c: SpectrumConfig) -> SpectrumEvent {
        SpectrumEvent::Config {
            center_hz: c.center_hz,
            bin_bw_hz: c.bin_bw_hz,
            bin_count: c.bin_count,
            total_bw_hz: c.total_bw_hz,
            default_bin_count: c.default_bin_count,
            default_bin_bw_hz: c.default_bin_bw_hz,
            session_id: c.session_id,
        }
    }
}

/// One spectrum, ready to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct SpectrumFrame {
    /// When the server sent it, in Unix milliseconds.
    pub utc_ms: i64,
    /// The centre the server stamped the frame with.
    pub center_hz: f64,
    /// The bin width of the latest config (frames do not carry it); 0 before the first config.
    pub bin_bw_hz: f64,
    /// Bin levels in dBFS, low to high frequency: bin i is at `center_hz + (i - db.len()/2) × bin_bw_hz` (the
    /// server's bin counts are all even).
    pub db: Vec<f32>,
}

/// What the spectrum socket brings.
#[derive(Clone, Debug, PartialEq)]
pub enum SpectrumEvent {
    Frame(SpectrumFrame),
    /// The view, as `SpectrumConfig` (which `SpectrumStream::config` keeps).
    Config {
        center_hz: u64,
        bin_bw_hz: f64,
        bin_count: u32,
        total_bw_hz: f64,
        default_bin_count: u32,
        default_bin_bw_hz: f64,
        session_id: String,
    },
    /// The answer to `ping`.
    Pong,
    /// Any other message, as sent.
    Other(Value),
}

/// One frame's bins as decoded, before the config's bin width is put with them.
#[derive(Clone, Debug, PartialEq)]
pub struct SpectrumBins {
    /// The frame's timestamp, in Unix nanoseconds.
    pub utc_ns: u64,
    pub center_hz: u64,
    /// Version 2's sequence number (None for version 1).
    pub seq: Option<u16>,
    /// dBFS, low to high frequency.
    pub db: Vec<f32>,
}

/// How the held codes turn into decibels.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Scale {
    /// Version 1: code − 256.
    V1,
    /// Version 2: (ref + code × step) / 100, in centidecibels.
    V2 { ref_cdb: i16, step_cdb: u8 },
}

/// Turns "SPEC" frames into bins: keeps the codes a full frame set and the deltas since have changed (in the
/// receiver's raw FFT order, which the deltas index), and rotates them into frequency order on the way out.
#[derive(Debug, Default)]
pub struct SpectrumDecoder {
    codes: Vec<u8>,
    scale: Option<Scale>,
    last_seq: Option<u16>,
    gaps: u64,
}

impl SpectrumDecoder {
    pub fn new() -> SpectrumDecoder {
        SpectrumDecoder::default()
    }

    /// Forgets the held codes (the bin count changed): deltas are skipped until the next full frame.
    pub fn reset(&mut self) {
        self.codes.clear();
        self.scale = None;
    }

    /// The codes held, 0 before a full frame.
    pub fn bin_count(&self) -> usize {
        if self.scale.is_some() { self.codes.len() } else { 0 }
    }

    /// Version 2 frames the server dropped for a slow reader, by the gaps in the sequence numbers. The next keyframe
    /// repairs what they changed.
    pub fn gaps(&self) -> u64 {
        self.gaps
    }

    /// Decodes one frame: Ok(None) for a delta with no full frame before it to apply to. A frame that disagrees
    /// with itself (a delta whose length is not its mask's, a full frame with no step) is an error and changes
    /// nothing.
    pub fn decode(&mut self, f: &[u8]) -> Result<Option<SpectrumBins>, Error> {
        if f.len() < V1_HEADER || &f[..4] != b"SPEC" {
            return Err(Error::Protocol("not a spectrum frame".into()));
        }
        match f[4] {
            1 => self.decode_v1(f),
            2 => self.decode_v2(f),
            v => Err(Error::Protocol(format!("spectrum frame of version {v}"))),
        }
    }

    fn decode_v1(&mut self, f: &[u8]) -> Result<Option<SpectrumBins>, Error> {
        let body = &f[V1_HEADER..];
        match f[5] {
            V1_FULL => {
                self.codes.clear();
                self.codes.extend_from_slice(body);
                self.scale = Some(Scale::V1);
            }
            V1_DELTA => {
                if self.scale != Some(Scale::V1) {
                    return Ok(None);
                }
                if body.len() < 2 {
                    return Err(Error::Protocol("spectrum delta too short".into()));
                }
                let count = u16::from_le_bytes([body[0], body[1]]) as usize;
                if 2 + count * 3 > body.len() {
                    return Err(Error::Protocol("spectrum delta shorter than its count".into()));
                }
                for c in body[2..2 + count * 3].as_chunks::<3>().0 {
                    let i = u16::from_le_bytes([c[0], c[1]]) as usize;
                    // an index past the end is skipped, as the reference client does
                    if let Some(code) = self.codes.get_mut(i) {
                        *code = c[2];
                    }
                }
            }
            flags => return Err(Error::Protocol(format!("spectrum frame flags {flags:#04x}"))),
        }
        Ok(Some(SpectrumBins {
            utc_ns: v1_time_ns(u64_at(f, 6)),
            center_hz: u64_at(f, 14),
            seq: None,
            db: self.bins(),
        }))
    }

    fn decode_v2(&mut self, f: &[u8]) -> Result<Option<SpectrumBins>, Error> {
        if f.len() < V2_HEADER {
            return Err(Error::Protocol("spectrum frame too short".into()));
        }
        let body = &f[V2_HEADER..];
        match f[5] {
            V2_FULL => {
                if body.len() < 3 || body[2] == 0 {
                    return Err(Error::Protocol("spectrum full frame without a scale".into()));
                }
                self.scale = Some(Scale::V2 {
                    ref_cdb: i16::from_le_bytes([body[0], body[1]]),
                    step_cdb: body[2],
                });
                self.codes.clear();
                self.codes.extend_from_slice(&body[3..]);
            }
            V2_DELTA => {
                if !matches!(self.scale, Some(Scale::V2 { .. })) {
                    return Ok(None);
                }
                let n = self.codes.len();
                let mask_len = n.div_ceil(8);
                if body.len() < mask_len {
                    return Err(Error::Protocol("spectrum delta shorter than its mask".into()));
                }
                // checked whole before a bin is touched: applied part way, the bins would stay wrong until the next
                // keyframe. Stray bits past the last bin count here, as the values a server setting them would
                // send, and are then not applied.
                let set: usize = body[..mask_len].iter().map(|b| b.count_ones() as usize).sum();
                if body.len() != mask_len + set {
                    return Err(Error::Protocol("spectrum delta length disagrees with its mask".into()));
                }
                let mut v = mask_len;
                for i in 0..n {
                    if body[i >> 3] & (1 << (i & 7)) != 0 {
                        self.codes[i] = body[v];
                        v += 1;
                    }
                }
            }
            flags => return Err(Error::Protocol(format!("spectrum frame flags {flags:#04x}"))),
        }
        let seq = u16::from_le_bytes([f[6], f[7]]);
        if self.last_seq.is_some_and(|last| seq != last.wrapping_add(1)) {
            self.gaps += 1;
        }
        self.last_seq = Some(seq);
        Ok(Some(SpectrumBins {
            utc_ns: u64_at(f, 8),
            center_hz: u64_at(f, 16),
            seq: Some(seq),
            db: self.bins(),
        }))
    }

    /// The held codes in dB, rotated from raw FFT order ([DC..+Nyquist, −Nyquist..DC]) to low-to-high frequency:
    /// left by n/2, so an odd count keeps every bin.
    fn bins(&self) -> Vec<f32> {
        let db = |c: u8| match self.scale {
            Some(Scale::V2 { ref_cdb, step_cdb }) => ((ref_cdb as f64 + c as f64 * step_cdb as f64) / 100.0) as f32,
            _ => c as f32 - 256.0,
        };
        let half = self.codes.len() / 2;
        self.codes[half..]
            .iter()
            .chain(&self.codes[..half])
            .map(|&c| db(c))
            .collect()
    }
}

fn u64_at(f: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(f[at..at + 8].try_into().expect("8 bytes"))
}

/// Version 1's timestamp: nanoseconds from the servers that send version 2, though the format's description says
/// milliseconds; a value too small to be nanoseconds since 2001 is taken as milliseconds.
fn v1_time_ns(t: u64) -> u64 {
    if t < 1_000_000_000_000_000 {
        t.saturating_mul(1_000_000)
    } else {
        t
    }
}

/// The spectrum websocket.
pub struct SpectrumStream {
    ws: WebSocket<MaybeTlsStream<TcpStream>>,
    decoder: SpectrumDecoder,
    config: Option<SpectrumConfig>,
    bytes: u64,
}

impl SpectrumStream {
    /// Opens the receiver's spectrum for `session_id`, the same id (and the same `admit`) as its audio socket; the
    /// server needs nothing else. A centre or bin width of 0 leaves the server's default view. The bin width is
    /// snapped first (`snap_bin_bw`): the server applies the opening view as given, without its zoom ladder.
    pub fn open(
        base: &str,
        session_id: &str,
        password: Option<&str>,
        center_hz: u64,
        bin_bw_hz: f64,
    ) -> Result<SpectrumStream, Error> {
        SpectrumStream::open_vfo(base, session_id, password, center_hz, bin_bw_hz, 0)
    }

    /// `open` for one of the session's VFOs: 0 is the main spectrum; a secondary needs the main one open first.
    pub fn open_vfo(
        base: &str,
        session_id: &str,
        password: Option<&str>,
        center_hz: u64,
        bin_bw_hz: f64,
        vfo: u32,
    ) -> Result<SpectrumStream, Error> {
        let url = spectrum_url(base, session_id, password, center_hz, bin_bw_hz, vfo)?;
        Ok(SpectrumStream {
            ws: connect_socket(&url, "spectrum")?,
            decoder: SpectrumDecoder::new(),
            config: None,
            bytes: 0,
        })
    }

    /// The latest config.
    pub fn config(&self) -> Option<&SpectrumConfig> {
        self.config.as_ref()
    }

    /// Frames the server dropped for a slow reader (see `SpectrumDecoder::gaps`).
    pub fn gaps(&self) -> u64 {
        self.decoder.gaps()
    }

    /// Bytes of frames and messages received so far.
    pub fn bytes_received(&self) -> u64 {
        self.bytes
    }

    /// The next event, waiting at most `timeout` (Ok(None) when nothing came). `Error::Closed` ends the stream.
    /// `Error::Refused` is the server's error message: fatal when the session could not be made (the server closes
    /// after it), otherwise only a refused command (a centre outside the receiver, too many commands a second).
    /// `Error::Protocol` is one frame that could not be read; the stream goes on.
    pub fn next(&mut self, timeout: Duration) -> Result<Option<SpectrumEvent>, Error> {
        if let Err(e) = set_read_timeout(&mut self.ws, timeout) {
            return Err(Error::Closed(e.to_string()));
        }
        loop {
            let msg = match self.ws.read() {
                Ok(Message::Binary(b)) => {
                    self.bytes += b.len() as u64;
                    if b.starts_with(b"SPEC") {
                        match self.frame(&b)? {
                            Some(f) => return Ok(Some(SpectrumEvent::Frame(f))),
                            // a delta before any full frame: wait for the keyframe
                            None => continue,
                        }
                    }
                    gunzip(&b)?
                }
                Ok(Message::Text(t)) => {
                    self.bytes += t.len() as u64;
                    t.as_str().to_string()
                }
                Ok(Message::Close(frame)) => {
                    let _ = self.ws.flush();
                    return Err(Error::Closed(frame.map_or(String::new(), |f| f.reason.to_string())));
                }
                Ok(_) => continue,
                Err(e) => return read_error(e),
            };
            return Ok(Some(match control_message(&msg)? {
                Control::Config(c) => {
                    // a new bin count makes the held codes meaningless; the server follows with a full frame
                    if self.decoder.bin_count() != 0 && self.decoder.bin_count() != c.bin_count as usize {
                        self.decoder.reset();
                    }
                    self.config = Some(c.clone());
                    c.into()
                }
                Control::Event(e) => e,
            }));
        }
    }

    fn frame(&mut self, b: &[u8]) -> Result<Option<SpectrumFrame>, Error> {
        Ok(self.decoder.decode(b)?.map(|bins| SpectrumFrame {
            utc_ms: (bins.utc_ns / 1_000_000) as i64,
            center_hz: bins.center_hz as f64,
            bin_bw_hz: self.config.as_ref().map_or(0.0, |c| c.bin_bw_hz),
            db: bins.db,
        }))
    }

    /// Moves and zooms the view: `{"type":"zoom","frequency","binBandwidth"}`, either left out when 0 (kept as
    /// it is). The server snaps the bin width (`zoom_geometry`), keeps the view inside its range, and answers with a
    /// config.
    pub fn zoom(&mut self, center_hz: u64, bin_bw_hz: f64) -> Result<(), Error> {
        self.send(zoom_message("zoom", center_hz, bin_bw_hz))
    }

    /// Moves the view: `{"type":"pan","frequency"}`.
    pub fn pan(&mut self, center_hz: u64) -> Result<(), Error> {
        self.send(zoom_message("pan", center_hz, 0.0))
    }

    /// Frames at 1/`divisor` of the full rate (1–8). The server's shared full-span view ignores it, until a zoom or
    /// pan moves this session onto a channel of its own.
    pub fn set_rate(&mut self, divisor: u32) -> Result<(), Error> {
        self.send(rate_message(divisor))
    }

    /// Back to the instance's full view.
    pub fn reset(&mut self) -> Result<(), Error> {
        self.send(json!({"type": "reset"}).to_string())
    }

    /// Asks for a config.
    pub fn get_status(&mut self) -> Result<(), Error> {
        self.send(json!({"type": "get_status"}).to_string())
    }

    /// `{"type":"ping"}`; the answer is `SpectrumEvent::Pong`.
    pub fn ping(&mut self) -> Result<(), Error> {
        self.send(json!({"type": "ping"}).to_string())
    }

    /// Says goodbye and drops the socket.
    pub fn close(mut self) {
        let _ = self.ws.close(None);
        let _ = self.ws.flush();
    }

    fn send(&mut self, text: String) -> Result<(), Error> {
        self.ws
            .send(Message::text(text))
            .map_err(|e| match read_error::<()>(e) {
                Ok(_) => Error::Http("the receiver is not taking commands (timed out)".into()),
                Err(e) => e,
            })
    }
}

/// `ws[s]://.../ws/user-spectrum?user_session_id&mode=binary8&version=2[&password][&vfo][&frequency][&bin_bandwidth]`:
/// the centre and bin width only when not 0, the bin width snapped, the VFO only when not the main one.
pub fn spectrum_url(
    base: &str,
    session_id: &str,
    password: Option<&str>,
    center_hz: u64,
    bin_bw_hz: f64,
    vfo: u32,
) -> Result<String, Error> {
    let mut q = format!(
        "{}/ws/user-spectrum?user_session_id={}&mode=binary8&version={SPECTRUM_VERSION}",
        ws_base(base)?,
        escape(session_id)
    );
    if let Some(p) = password.filter(|p| !p.is_empty()) {
        q += &format!("&password={}", escape(p));
    }
    if vfo > 0 {
        q += &format!("&vfo={vfo}");
    }
    if center_hz > 0 {
        q += &format!("&frequency={center_hz}");
    }
    if bin_bw_hz > 0.0 && bin_bw_hz.is_finite() {
        q += &format!("&bin_bandwidth={}", snap_bin_bw(bin_bw_hz));
    }
    Ok(q)
}

/// A zoom or pan command; 0 leaves a field out, as the server's `omitempty` would.
pub fn zoom_message(kind: &str, center_hz: u64, bin_bw_hz: f64) -> String {
    let mut m = serde_json::Map::new();
    m.insert("type".into(), kind.into());
    if center_hz > 0 {
        m.insert("frequency".into(), center_hz.into());
    }
    if bin_bw_hz > 0.0 && bin_bw_hz.is_finite() {
        m.insert("binBandwidth".into(), bin_bw_hz.into());
    }
    Value::Object(m).to_string()
}

/// `{"type":"set_rate","divisor"}`, held to 1–8 as the server holds it.
pub fn rate_message(divisor: u32) -> String {
    json!({"type": "set_rate", "divisor": divisor.clamp(1, MAX_RATE_DIVISOR)}).to_string()
}

/// The bin width the server uses for `requested`: its ladder of 0.5, 1, 2, 5, 10, 20, 50, 100, 200, 300, 500,
/// 1000, 2000 and 5000 Hz (each value taking the requests nearest it), and from 7500 Hz up exactly what was asked,
/// which is how the full-span default (the range over the bin count) passes.
pub fn snap_bin_bw(requested: f64) -> f64 {
    const LADDER: [(f64, f64); 14] = [
        (0.75, 0.5),
        (1.5, 1.0),
        (3.0, 2.0),
        (7.0, 5.0),
        (15.0, 10.0),
        (35.0, 20.0),
        (75.0, 50.0),
        (150.0, 100.0),
        (250.0, 200.0),
        (400.0, 300.0),
        (750.0, 500.0),
        (1500.0, 1000.0),
        (3500.0, 2000.0),
        (7500.0, 5000.0),
    ];
    LADDER
        .iter()
        .find(|(below, _)| requested < *below)
        .map_or(requested, |&(_, safe)| safe)
}

/// What a zoom to `requested` Hz a bin gives, as (bin width, bin count), from the session's `current_count` and
/// the instance's `default_count`: narrower than 0.5 Hz takes the bin count down to 256 at 0.5 Hz; wider than
/// 200 Hz doubles a reduced count back towards the default; otherwise the count stays and the width is
/// `snap_bin_bw`'s.
pub fn zoom_geometry(requested: f64, current_count: u32, default_count: u32) -> (f64, u32) {
    if requested < MIN_BIN_BW_HZ && current_count > MIN_BIN_COUNT {
        let mut count = current_count;
        while count > MIN_BIN_COUNT {
            count /= 2;
        }
        (MIN_BIN_BW_HZ, count.max(MIN_BIN_COUNT))
    } else if requested > RESTORE_BIN_BW_HZ && current_count < default_count {
        (snap_bin_bw(requested), (current_count * 2).min(default_count))
    } else {
        (snap_bin_bw(requested), current_count)
    }
}

/// The centre the server uses for a view of `bin_bw_hz` × `bin_count` on a receiver covering `min_hz`–`max_hz`:
/// moved in so the whole span stays inside (a span wider than the receiver is centred on half its width).
pub fn clamp_center(center_hz: u64, bin_bw_hz: f64, bin_count: u32, min_hz: u64, max_hz: u64) -> u64 {
    let span = bin_bw_hz * bin_count as f64;
    if span <= 0.0 {
        return center_hz;
    }
    let half = (span / 2.0).round() as u64;
    let lo = min_hz.max(half);
    let hi = if max_hz > half && max_hz - half > lo {
        max_hz - half
    } else {
        lo
    };
    center_hz.clamp(lo, hi)
}

/// A gzipped control message, as the server sends them all.
fn gunzip(b: &[u8]) -> Result<String, Error> {
    let mut text = String::new();
    flate2::read::GzDecoder::new(b)
        .take(MAX_CONTROL)
        .read_to_string(&mut text)
        .map_err(|e| Error::Protocol(format!("spectrum message not readable ({e})")))?;
    Ok(text)
}

/// A control message, read.
#[derive(Debug, PartialEq)]
pub(crate) enum Control {
    Config(SpectrumConfig),
    Event(SpectrumEvent),
}

/// A control message: config (or status, its old name), error, pong.
pub(crate) fn control_message(text: &str) -> Result<Control, Error> {
    let v: Value =
        serde_json::from_str(text).map_err(|_| Error::Protocol(format!("message not JSON: {}", first_line(text))))?;
    match v["type"].as_str().unwrap_or("") {
        "config" | "status" => {
            let count = |k: &str| v[k].as_u64().map_or(0, |n| n.min(u32::MAX as u64) as u32);
            let num = |k: &str| v[k].as_f64().unwrap_or(0.0);
            let bin_count = count("binCount");
            let bin_bw_hz = num("binBandwidth");
            let total = num("totalBandwidth");
            Ok(Control::Config(SpectrumConfig {
                center_hz: v["centerFreq"].as_f64().map_or(0, |f| f.max(0.0).round() as u64),
                bin_count,
                bin_bw_hz,
                total_bw_hz: if total > 0.0 {
                    total
                } else {
                    bin_count as f64 * bin_bw_hz
                },
                default_bin_count: count("defaultBinCount"),
                default_bin_bw_hz: num("defaultBinBandwidth"),
                session_id: v["sessionId"].as_str().unwrap_or("").to_string(),
            }))
        }
        "error" => Err(Error::Refused {
            status: v["status"].as_u64().map_or(0, |s| s.min(u16::MAX as u64) as u16),
            reason: v["error"].as_str().unwrap_or("").to_string(),
        }),
        "pong" => Ok(Control::Event(SpectrumEvent::Pong)),
        _ => Ok(Control::Event(SpectrumEvent::Other(v))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [u32 LE length][frame] records.
    fn records(b: &[u8]) -> Vec<&[u8]> {
        let mut out = Vec::new();
        let mut o = 0;
        while o < b.len() {
            let n = u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as usize;
            out.push(&b[o + 4..o + 4 + n]);
            o += 4 + n;
        }
        out
    }

    type Want = (u64, u64, u16, Vec<f32>);

    /// What the Go client produced for each frame: [u8 has][u64 ts][u64 centre][u16 seq][u32 n][f32 × n].
    fn wants(b: &[u8]) -> Vec<Option<Want>> {
        let mut out = Vec::new();
        let mut o = 0;
        let u64_at = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
        while o < b.len() {
            if b[o] == 0 {
                out.push(None);
                o += 1;
                continue;
            }
            let ts = u64_at(o + 1);
            let centre = u64_at(o + 9);
            let seq = u16::from_le_bytes([b[o + 17], b[o + 18]]);
            let n = u32::from_le_bytes(b[o + 19..o + 23].try_into().unwrap()) as usize;
            let db = b[o + 23..o + 23 + 4 * n]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&c| f32::from_le_bytes(c))
                .collect();
            out.push(Some((ts, centre, seq, db)));
            o += 23 + 4 * n;
        }
        out
    }

    fn check(name: &str, version_2: bool) -> SpectrumDecoder {
        let pkts = std::fs::read(format!("tests/data/{name}.pkts")).unwrap();
        let want = std::fs::read(format!("tests/data/{name}.want")).unwrap();
        let (frames, wants) = (records(&pkts), wants(&want));
        assert_eq!(frames.len(), wants.len());
        let mut d = SpectrumDecoder::new();
        for (i, (f, w)) in frames.iter().zip(&wants).enumerate() {
            let got = d.decode(f).unwrap();
            match (got, w) {
                (None, None) => {}
                (Some(g), Some((ts, centre, seq, db))) => {
                    assert_eq!(g.utc_ns, *ts, "frame {i}");
                    assert_eq!(g.center_hz, *centre, "frame {i}");
                    assert_eq!(g.seq, version_2.then_some(*seq), "frame {i}");
                    assert_eq!(g.db.len(), db.len(), "frame {i}");
                    for (k, (a, b)) in g.db.iter().zip(db).enumerate() {
                        assert_eq!(a.to_bits(), b.to_bits(), "frame {i} bin {k}: {a} {b}");
                    }
                }
                (g, w) => panic!("frame {i}: got {g:?}, want {w:?}"),
            }
        }
        d
    }

    #[test]
    fn version_2_frames() {
        // the server's encoder: deltas, a frame where every bin moved, a carrier outgrowing the scale, two frames
        // dropped for a slow client, NaN and infinities and a bin above 0 dBFS, 1024 to 256 bins and back, a
        // keyframe after 50 deltas, a pan, an odd bin count
        let d = check("spec_v2", true);
        assert_eq!(d.gaps(), 1);
        assert_eq!(d.bin_count(), 7);
    }

    #[test]
    fn version_1_frames() {
        // binary8 from a server older than version 2: full and index-value deltas, 512 and 128 bins
        let d = check("spec_v1", false);
        assert_eq!(d.gaps(), 0);
    }

    fn v2(flags: u8, seq: u16, body: &[u8]) -> Vec<u8> {
        let mut f = b"SPEC".to_vec();
        f.extend([2, flags]);
        f.extend(seq.to_le_bytes());
        f.extend(1_765_000_000_123_456_789u64.to_le_bytes());
        f.extend(14_074_000u64.to_le_bytes());
        f.extend(body);
        f
    }

    #[test]
    fn frequency_order() {
        // raw FFT order: bins 0..3 are DC and up, 4..7 the negative half
        let mut d = SpectrumDecoder::new();
        let body = [0xF0, 0xD8, 2, 0, 1, 2, 3, 4, 5, 6, 7]; // ref -100.00 dB, step 0.02 dB
        let b = d.decode(&v2(V2_FULL, 1, &body)).unwrap().unwrap();
        let want: Vec<f32> = [4, 5, 6, 7, 0, 1, 2, 3]
            .iter()
            .map(|&c| ((-10000.0 + c as f64 * 2.0) / 100.0) as f32)
            .collect();
        assert_eq!(b.db, want);
        assert_eq!(b.center_hz, 14_074_000);
        assert_eq!(b.utc_ns, 1_765_000_000_123_456_789);
        // a delta writing raw bins 1 and 6
        let b = d.decode(&v2(V2_DELTA, 2, &[0b0100_0010, 100, 200])).unwrap().unwrap();
        assert_eq!(b.db[2], -96.0); // raw 6
        assert_eq!(b.db[5], -98.0); // raw 1
        assert_eq!(d.gaps(), 0);
        d.decode(&v2(V2_DELTA, 9, &[0])).unwrap();
        assert_eq!(d.gaps(), 1);
        // the sequence wraps without a gap
        d.decode(&v2(V2_DELTA, u16::MAX, &[0])).unwrap();
        d.decode(&v2(V2_DELTA, 0, &[0])).unwrap();
        assert_eq!(d.gaps(), 2);
    }

    #[test]
    fn bad_frames() {
        let mut d = SpectrumDecoder::new();
        // nothing to apply a delta to
        assert_eq!(d.decode(&v2(V2_DELTA, 1, &[1, 5])).unwrap(), None);
        assert!(matches!(d.decode(b"SPEC"), Err(Error::Protocol(_))));
        assert!(matches!(d.decode(&[0u8; 30]), Err(Error::Protocol(_))));
        let mut f = v2(V2_FULL, 1, &[0, 0, 50, 1, 2]);
        f[4] = 3;
        assert!(matches!(d.decode(&f), Err(Error::Protocol(_))));
        assert!(matches!(d.decode(&v2(0x07, 1, &[])), Err(Error::Protocol(_))));
        // a full frame with no step, or no scale
        assert!(matches!(
            d.decode(&v2(V2_FULL, 1, &[0, 0, 0, 1])),
            Err(Error::Protocol(_))
        ));
        assert!(matches!(d.decode(&v2(V2_FULL, 1, &[0, 0])), Err(Error::Protocol(_))));
        // version 2 shorter than its header
        assert!(matches!(d.decode(&v2(V2_FULL, 1, &[])[..23]), Err(Error::Protocol(_))));

        d.decode(&v2(V2_FULL, 1, &[0, 0, 100, 1, 2, 3, 4, 5, 6, 7, 8, 9]))
            .unwrap();
        let before = d.bins();
        // mask needs two bytes for nine bins; values disagree with the mask: nothing applied
        assert!(matches!(d.decode(&v2(V2_DELTA, 2, &[1])), Err(Error::Protocol(_))));
        assert!(matches!(
            d.decode(&v2(V2_DELTA, 2, &[3, 0, 9])),
            Err(Error::Protocol(_))
        ));
        assert!(matches!(
            d.decode(&v2(V2_DELTA, 2, &[1, 0, 9, 9])),
            Err(Error::Protocol(_))
        ));
        assert_eq!(d.bins(), before);
        // a stray bit past the ninth bin is counted, not applied
        let b = d.decode(&v2(V2_DELTA, 3, &[0, 0b10, 77])).unwrap().unwrap();
        assert_eq!(b.db, before);

        // a version 1 delta does not apply to version 2 codes, and the reverse
        let mut v1 = b"SPEC".to_vec();
        v1.extend([1, V1_DELTA]);
        v1.extend([0u8; 16]);
        v1.extend([1, 0, 0, 0, 9]);
        assert_eq!(d.decode(&v1).unwrap(), None);
        d.reset();
        assert_eq!(d.bin_count(), 0);
        assert_eq!(d.decode(&v2(V2_DELTA, 4, &[0, 0])).unwrap(), None);
    }

    fn v1(flags: u8, ts: u64, body: &[u8]) -> Vec<u8> {
        let mut f = b"SPEC".to_vec();
        f.extend([1, flags]);
        f.extend(ts.to_le_bytes());
        f.extend(7_000_000u64.to_le_bytes());
        f.extend(body);
        f
    }

    #[test]
    fn version_1_details() {
        let mut d = SpectrumDecoder::new();
        let b = d
            .decode(&v1(V1_FULL, 1_765_000_000_000, &[156, 200, 0, 255]))
            .unwrap()
            .unwrap();
        assert_eq!(b.db, vec![-256.0, -1.0, -100.0, -56.0]);
        // milliseconds, from a server that sent what the format says
        assert_eq!(b.utc_ns, 1_765_000_000_000_000_000);
        assert_eq!(b.seq, None);
        // an index past the end is skipped
        let b = d
            .decode(&v1(V1_DELTA, 1_765_000_000_100_000_000, &[2, 0, 1, 0, 10, 9, 0, 20]))
            .unwrap()
            .unwrap();
        assert_eq!(b.db, vec![-256.0, -1.0, -100.0, -246.0]);
        assert_eq!(b.utc_ns, 1_765_000_000_100_000_000);
        assert!(matches!(d.decode(&v1(V1_DELTA, 0, &[2])), Err(Error::Protocol(_))));
        assert!(matches!(
            d.decode(&v1(V1_DELTA, 0, &[2, 0, 1, 0, 10])),
            Err(Error::Protocol(_))
        ));
        // float32 frames are never asked for
        assert!(matches!(d.decode(&v1(0x01, 0, &[0, 0, 0, 0])), Err(Error::Protocol(_))));
    }

    #[test]
    fn control_messages() {
        let config = gunzip(&std::fs::read("tests/data/spec_config.gz").unwrap()).unwrap();
        let Control::Config(c) = control_message(&config).unwrap() else {
            panic!()
        };
        assert_eq!(
            c,
            SpectrumConfig {
                center_hz: 15_000_000,
                bin_count: 1024,
                bin_bw_hz: 29296.875,
                total_bw_hz: 30e6,
                default_bin_count: 1024,
                default_bin_bw_hz: 29296.875,
                session_id: "5f0c3e7a-1111-4222-8333-944455556666".into(),
            }
        );
        let error = gunzip(&std::fs::read("tests/data/spec_error.gz").unwrap()).unwrap();
        assert!(matches!(
            control_message(&error),
            Err(Error::Refused { status: 429, reason }) if reason == "Rate limit exceeded. Please slow down."
        ));
        let pong = gunzip(&std::fs::read("tests/data/spec_pong.gz").unwrap()).unwrap();
        assert_eq!(control_message(&pong).unwrap(), Control::Event(SpectrumEvent::Pong));

        // an older server: "status", no total or defaults
        let Control::Config(c) =
            control_message(r#"{"type":"status","centerFreq":7100000,"binCount":512,"binBandwidth":20}"#).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            (c.center_hz, c.bin_count, c.total_bw_hz, c.default_bin_count),
            (7_100_000, 512, 10240.0, 0)
        );
        assert!(matches!(
            control_message(r#"{"type":"error","error":"x"}"#),
            Err(Error::Refused { status: 0, .. })
        ));
        assert!(matches!(
            control_message(r#"{"type":"news"}"#),
            Ok(Control::Event(SpectrumEvent::Other(_)))
        ));
        assert!(matches!(control_message("nope"), Err(Error::Protocol(_))));
        assert!(matches!(gunzip(b"not gzip"), Err(Error::Protocol(_))));
    }

    #[test]
    fn urls() {
        let sid = "5f0c3e7a-1111-4222-8333-944455556666";
        assert_eq!(
            spectrum_url("https://rx.example.org/", sid, None, 0, 0.0, 0).unwrap(),
            format!("wss://rx.example.org/ws/user-spectrum?user_session_id={sid}&mode=binary8&version=2")
        );
        assert_eq!(
            spectrum_url("http://10.0.0.2:8080", sid, Some("p w"), 14_074_000, 2.5, 0).unwrap(),
            format!(
                "ws://10.0.0.2:8080/ws/user-spectrum?user_session_id={sid}&mode=binary8&version=2&password=p%20w\
                 &frequency=14074000&bin_bandwidth=2"
            )
        );
        assert_eq!(
            spectrum_url("http://h", sid, Some(""), 15_000_000, 29296.875, 2).unwrap(),
            format!(
                "ws://h/ws/user-spectrum?user_session_id={sid}&mode=binary8&version=2&vfo=2&frequency=15000000\
                 &bin_bandwidth=29296.875"
            )
        );
        assert!(spectrum_url("h", sid, None, 0, 0.0, 0).is_err());
    }

    #[test]
    fn commands() {
        assert_eq!(
            zoom_message("zoom", 14_074_000, 10.0),
            r#"{"binBandwidth":10.0,"frequency":14074000,"type":"zoom"}"#
        );
        assert_eq!(zoom_message("zoom", 0, 0.25), r#"{"binBandwidth":0.25,"type":"zoom"}"#);
        assert_eq!(
            zoom_message("pan", 7_000_000, 0.0),
            r#"{"frequency":7000000,"type":"pan"}"#
        );
        assert_eq!(rate_message(0), r#"{"divisor":1,"type":"set_rate"}"#);
        assert_eq!(rate_message(3), r#"{"divisor":3,"type":"set_rate"}"#);
        assert_eq!(rate_message(20), r#"{"divisor":8,"type":"set_rate"}"#);
    }

    #[test]
    fn zoom_ladder() {
        // the Go copy of the server's ladder: requested, current count -> bin width, count (default count 1024)
        let table = std::fs::read_to_string("tests/data/spec_zoom.txt").unwrap();
        let mut rows = 0;
        for line in table.lines() {
            let f: Vec<f64> = line.split(' ').map(|x| x.parse().unwrap()).collect();
            let (bw, count) = zoom_geometry(f[0], f[1] as u32, 1024);
            assert_eq!((bw, count), (f[2], f[3] as u32), "{line}");
            if f[1] as u32 == 1024 {
                assert_eq!(snap_bin_bw(f[0]), f[2], "{line}");
            }
            rows += 1;
        }
        assert_eq!(rows, 140);
    }

    #[test]
    fn centre_clamp() {
        // centre, bin width, count, receiver min, max -> the centre the Go copy of the server's clamp gave
        let table = std::fs::read_to_string("tests/data/spec_clamp.txt").unwrap();
        for line in table.lines() {
            let f: Vec<f64> = line.split(' ').map(|x| x.parse().unwrap()).collect();
            let got = clamp_center(f[0] as u64, f[1], f[2] as u32, f[3] as u64, f[4] as u64);
            assert_eq!(got, f[5] as u64, "{line}");
        }
    }
}
