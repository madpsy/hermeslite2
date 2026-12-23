//! TCI (the ExpertSDR3 protocol, 2.0): CAT over a WebSocket with the audio in it, for programs that speak it (JTDX,
//! MSHV, loggers, CW skimmers, amplifiers): the receive VFO's audio to the program, and the program's own audio
//! out when it transmits ("trx:0,true,tci"), paced by the server's TX_CHRONO requests. One transceiver (trx 0) with
//! two channels: VFO A receives, VFO B transmits when split. The browser serving CAT (`cat.rs`) carries out the
//! changes; this only translates, and tells the program what changes.
//!
//! I/Q (`iq_start`): the radio's own, at TCI's four rates (48, 96, 192 or 384 kHz) round the DDS (`dds`; the VFO
//! when I/Q starts, and again when the VFO leaves the span), from a receiver of the program's own on the serving
//! browser's radio: it shares a DDC with the browser's receivers when within one's span, or takes one of its own
//! (the status bar shows TCI's). It is the radio's I/Q referred to the antenna as the receivers' is (the LNA's gain
//! taken out), quiet while transmitting, no AGC. `iq_stop` keeps the receiver a few seconds, for a program that
//! only restarts it.

use crate::iqrx::{IqRx, Owner};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use std::net::SocketAddr;
use tokio::net::TcpListener;
use tokio::sync::watch;
use wire::pb;
use wire::pb::cat_command::Op;

use crate::cat::CatHub;

/// Audio blocks: 1024 frames (21.3 ms at 48 kHz), as `audio_stream_samples` says (it counts scalars, stereo).
const BLOCK_FRAMES: usize = 1024;
const RATE: u32 = 48_000;
const MAX_CONNECTIONS: usize = 8;
/// A text message's length.
const MAX_TEXT: usize = 16 * 1024;

/// TCI's stream types and sample formats.
mod stream {
    pub const IQ: u32 = 0;
    pub const RX_AUDIO: u32 = 1;
    pub const TX_AUDIO: u32 = 2;
    pub const TX_CHRONO: u32 = 3;
    pub const INT16: u32 = 0;
    pub const INT32: u32 = 2;
    pub const FLOAT32: u32 = 3;
}

/// A stream frame: the 64-byte header (16 little-endian u32: receiver, rate, format, codec, crc, length in scalars,
/// type, channels, 8 reserved) and float32 samples.
pub fn frame(kind: u32, channels: u32, samples: &[f32]) -> Vec<u8> {
    frame_at(RATE, kind, channels, samples)
}

/// A frame at `rate` (I/Q's: its length counts I and Q apart, twice the pairs).
pub fn frame_at(rate: u32, kind: u32, channels: u32, samples: &[f32]) -> Vec<u8> {
    let mut b = Vec::with_capacity(64 + samples.len() * 4);
    for v in [0u32, rate, stream::FLOAT32, 0, 0, samples.len() as u32, kind, channels] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.resize(64, 0);
    for s in samples {
        b.extend_from_slice(&s.to_le_bytes());
    }
    b
}

/// A program's TX audio frame as mono at 48 kHz (None: not TX audio, or a format or rate it can't be).
pub fn tx_samples(b: &[u8]) -> Option<Vec<f32>> {
    let h = |i: usize| b.get(i * 4..i * 4 + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]));
    let (rate, format, length, kind, channels) = (h(1)?, h(2)?, h(5)? as usize, h(6)?, h(7)?.max(1) as usize);
    if kind != stream::TX_AUDIO || rate != RATE || channels > 2 {
        return None;
    }
    let data = b.get(64..)?;
    let scalars: Vec<f32> = match format {
        stream::FLOAT32 => data.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect(),
        stream::INT16 => data.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32_768.0).collect(),
        stream::INT32 => data
            .chunks_exact(4)
            .map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f32 / 2_147_483_648.0)
            .collect(),
        _ => return None,
    };
    let n = length.min(scalars.len());
    Some(
        scalars[..n]
            .chunks_exact(channels)
            .map(|f| (f.iter().sum::<f32>() / channels as f32).clamp(-1.0, 1.0))
            .filter(|v| v.is_finite())
            .collect(),
    )
}

/// Raises audio's rate by a whole factor: a windowed-sinc low-pass (cut at 0.45 of the input rate, ~80 dB of image
/// rejection), in polyphase form.
pub struct Upsampler {
    up: usize,
    /// phases[k][j]: tap k + up·j.
    phases: Vec<Vec<f32>>,
    /// The latest input, newest last.
    hist: Vec<f32>,
}

impl Upsampler {
    const TAPS_PER_PHASE: usize = 24;

    pub fn new(up: usize) -> Upsampler {
        let up = up.max(1);
        let n = Self::TAPS_PER_PHASE * up;
        let fc = 0.45 / up as f64;
        let mid = (n - 1) as f64 / 2.0;
        let h: Vec<f64> = (0..n)
            .map(|i| {
                let t = i as f64 - mid;
                let sinc = if t == 0.0 {
                    2.0 * fc
                } else {
                    (2.0 * std::f64::consts::PI * fc * t).sin() / (std::f64::consts::PI * t)
                };
                let x = 2.0 * std::f64::consts::PI * i as f64 / (n - 1) as f64;
                let w = 0.35875 - 0.48829 * x.cos() + 0.14128 * (2.0 * x).cos() - 0.01168 * (3.0 * x).cos();
                sinc * w * up as f64
            })
            .collect();
        let phases = (0..up).map(|k| (0..Self::TAPS_PER_PHASE).map(|j| h[k + up * j] as f32).collect()).collect();
        Upsampler { up, phases, hist: vec![0.0; Self::TAPS_PER_PHASE] }
    }

    pub fn factor(&self) -> usize {
        self.up
    }

    pub fn run(&mut self, x: &[f32]) -> Vec<f32> {
        if self.up == 1 {
            return x.to_vec();
        }
        let mut out = Vec::with_capacity(x.len() * self.up);
        for &v in x {
            self.hist.rotate_left(1);
            *self.hist.last_mut().unwrap() = v;
            for p in &self.phases {
                // (tap j meets the input j samples back)
                out.push(p.iter().zip(self.hist.iter().rev()).map(|(a, b)| a * b).sum());
            }
        }
        out
    }
}

/// TCI's modulation names for Hamlib's.
fn tci_mode(hamlib: &str) -> &'static str {
    match hamlib {
        "USB" => "usb",
        "LSB" => "lsb",
        "CW" | "CWR" => "cw",
        "AM" => "am",
        "AMS" => "sam",
        "FM" => "nfm",
        "PKTUSB" => "digu",
        "PKTLSB" => "digl",
        _ => "usb",
    }
}

fn hamlib_mode(tci: &str) -> Option<&'static str> {
    Some(match tci {
        "usb" => "USB",
        "lsb" => "LSB",
        "cw" => "CW",
        "am" => "AM",
        "sam" => "AMS",
        "fm" | "nfm" => "FM",
        "digu" => "PKTUSB",
        "digl" => "PKTLSB",
        _ => return None,
    })
}

fn b(v: bool) -> &'static str {
    if v { "true" } else { "false" }
}

/// The state as TCI's notifications, each with its key (what a change replaces).
pub fn events(s: &pb::CatState) -> Vec<(&'static str, String)> {
    vec![
        ("vfo0", format!("vfo:0,0,{};", s.rx_hz)),
        ("vfo1", format!("vfo:0,1,{};", if s.split { s.tx_hz } else { s.rx_hz })),
        ("modulation", format!("modulation:0,{};", tci_mode(&s.rx_mode))),
        ("rx_filter_band", format!("rx_filter_band:0,{},{};", s.rx_low_hz, s.rx_high_hz)),
        ("rit_enable", format!("rit_enable:0,{};", b(s.rit_hz != 0))),
        ("rit_offset", format!("rit_offset:0,{};", s.rit_hz)),
        ("xit_enable", format!("xit_enable:0,{};", b(s.xit_hz != 0))),
        ("xit_offset", format!("xit_offset:0,{};", s.xit_hz)),
        ("split_enable", format!("split_enable:0,{};", b(s.split))),
        ("tx_enable", format!("tx_enable:0,{};", b(s.can_tx))),
        ("trx", format!("trx:0,{};", b(s.ptt))),
        ("tune", format!("tune:0,{};", b(s.tune))),
    ]
}

/// Switches a program set (PTT, tune), told as set until the state shows them (or 1.5 s: then the state, if it
/// never did).
#[derive(Default)]
pub struct Claims(Vec<(&'static str, bool, std::time::Instant)>);

impl Claims {
    pub fn set(&mut self, key: &'static str, on: bool) {
        self.0.retain(|(k, ..)| *k != key);
        self.0.push((key, on, std::time::Instant::now()));
    }

    pub fn apply(&mut self, now: &mut [(&'static str, String)]) {
        self.0.retain(|(key, on, at)| {
            let want = format!("{key}:0,{};", b(*on));
            let Some((_, e)) = now.iter_mut().find(|(k, _)| k == key) else { return false };
            if *e == want || at.elapsed() > Duration::from_millis(1_500) {
                return false;
            }
            *e = want;
            true
        });
    }
}

/// The notifications that differ from what the program was told, and `also` whether or not.
pub fn news(told: &[(&'static str, String)], now: &[(&'static str, String)], also: Option<&str>) -> String {
    let mut out = String::new();
    for (k, e) in now {
        if Some(*k) == also || told.iter().find(|(x, _)| x == k).map(|(_, v)| v) != Some(e) {
            out += e;
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// I/Q

/// How long a stopped I/Q stream keeps its receiver: a program that starts it again within this finds it as it was
/// (SDC restarts I/Q whenever it is unhappy, and a DDC given up and taken again would stall the browser's receivers
/// on it each time).
const IQ_LINGER: Duration = Duration::from_secs(3);

/// One program's I/Q.
struct Iq {
    rate: u32,
    on: bool,
    /// The DDS (Hz): None until set or I/Q starts (then the VFO).
    dds: Option<i64>,
    rx: Option<IqRx>,
    /// When it was stopped (the receiver goes IQ_LINGER after).
    stopped: Option<std::time::Instant>,
    /// The last rate asked that wasn't one of the four, and the answer: asked again, it isn't answered again (SDC
    /// asks again at once on every answer that isn't its own, for ever).
    refused: Option<(i64, u32)>,
    /// The VFO as last seen (the DDS follows it only when it moves).
    vfo: Option<u64>,
}

impl Default for Iq {
    fn default() -> Self {
        Iq { rate: engine::IQ_RATES[0], on: false, dds: None, rx: None, stopped: None, refused: None, vfo: None }
    }
}

impl Iq {
    /// The receiver as asked (made, moved, or made again on the serving browser's radio). False: no radio to take
    /// I/Q from (nobody serves CAT, or its session holds no radio).
    fn ensure(&mut self, hub: &CatHub) -> bool {
        let Some(engine) = hub.engine() else {
            self.rx = None;
            return false;
        };
        let dds = *self.dds.get_or_insert_with(|| hub.state().map_or(0, |s| s.rx_hz as i64));
        let (center, rate) = (dds as f64, self.rate);
        match self.rx.as_mut() {
            Some(r) if Arc::ptr_eq(&r.engine, &engine) => r.retune(center, rate),
            _ => {
                self.rx = None;
                tracing::info!("TCI: I/Q at {} kHz round {:.3} MHz", rate / 1000, center / 1e6);
                self.rx = Some(IqRx::new(engine, Owner::Tci, center, rate));
            }
        }
        true
    }

    /// The program's command: what to tell it.
    fn command(&mut self, a: Ask, hub: &CatHub) -> String {
        match a {
            Ask::IqRate(Some(r)) => match engine::IQ_RATES.into_iter().find(|&x| x as i64 == r) {
                Some(rate) => {
                    self.rate = rate;
                    self.refused = None;
                    if self.on {
                        self.ensure(hub);
                    }
                    format!("iq_samplerate:{rate};")
                }
                None => {
                    let again = self.refused == Some((r, self.rate));
                    self.refused = Some((r, self.rate));
                    if again { String::new() } else { format!("iq_samplerate:{};", self.rate) }
                }
            },
            Ask::IqRate(None) => format!("iq_samplerate:{};", self.rate),
            Ask::IqStart => {
                if self.ensure(hub) {
                    self.on = true;
                    self.stopped = None;
                    "iq_start:0;".into()
                } else {
                    tracing::info!("TCI: I/Q refused: no browser serving CAT holds a radio");
                    "iq_stop:0;".into()
                }
            }
            Ask::IqStop => {
                if self.on {
                    self.on = false;
                    self.stopped = Some(std::time::Instant::now());
                }
                "iq_stop:0;".into()
            }
            Ask::Dds(Some(hz)) => {
                self.dds = Some(hz);
                if self.on {
                    self.ensure(hub);
                }
                format!("dds:0,{hz};")
            }
            Ask::Dds(None) => {
                format!("dds:0,{};", self.dds.or_else(|| hub.state().map(|s| s.rx_hz as i64)).unwrap_or(0))
            }
            _ => String::new(),
        }
    }

    /// The state changed: if the VFO moved out of I/Q's span, the DDS follows it (and the program is told). (A DDS
    /// the program set away from the VFO stays until the VFO moves.)
    fn follow(&mut self, rx_hz: u64, hub: &CatHub) -> String {
        // (the first seen is where it is, not a move)
        if self.vfo.replace(rx_hz).is_none_or(|v| v == rx_hz) {
            return String::new();
        }
        let Some(dds) = self.dds.filter(|_| self.on) else { return String::new() };
        if ((rx_hz as i64 - dds).abs() as f64) < 0.4 * self.rate as f64 {
            return String::new();
        }
        self.dds = Some(rx_hz as i64);
        self.ensure(hub);
        format!("dds:0,{rx_hz};")
    }

    /// Now and then: a stopped stream's receiver goes after the linger; a running one follows the serving browser to
    /// its radio, and stops (the program told) when there is none.
    fn tick(&mut self, hub: &CatHub) -> String {
        if !self.on {
            if self.stopped.is_some_and(|t| t.elapsed() >= IQ_LINGER) {
                self.stopped = None;
                self.rx = None;
            }
            return String::new();
        }
        if self.ensure(hub) {
            return String::new();
        }
        tracing::info!("TCI: I/Q stopped: no browser serving CAT holds a radio now");
        self.on = false;
        "iq_stop:0;".into()
    }

    /// What wakes the connection when I/Q arrives.
    fn notify(&self) -> Option<Arc<tokio::sync::Notify>> {
        self.rx.as_ref().filter(|_| self.on).map(|r| r.notify.clone())
    }

    /// The I/Q waiting, as frames (blocks at another rate, the tail of the one before, are passed over).
    fn frames(&mut self) -> Vec<Vec<u8>> {
        let Some(r) = self.rx.as_ref() else { return vec![] };
        let q: Vec<engine::AudioFrame> = r.sink.frames.lock().drain(..).collect();
        if !self.on {
            return vec![];
        }
        q.into_iter()
            .filter(|f| f.rate == self.rate && f.channels == 2)
            .map(|f| frame_at(f.rate, stream::IQ, 2, &f.samples))
            .collect()
    }
}

/// What a connection opens with: the device, its limits and modes, the state, the audio stream's form, then READY.
pub fn init_burst(s: Option<&pb::CatState>) -> String {
    let mut out = String::from(
        "vfo_limits:10000,38400000;if_limits:-24000,24000;trx_count:1;channels_count:2;device:HL2TRX;receive_only:false;\
         modulations_list:usb,lsb,cw,am,sam,nfm,digu,digl;protocol:ExpertSDR3,2.0;",
    );
    out += &format!("iq_samplerate:{};", engine::IQ_RATES[0]);
    if let Some(s) = s {
        out += &format!("rx_enable:0,true;dds:0,{};", s.rx_hz);
        for (_, e) in events(s) {
            out += &e;
        }
    }
    out += "audio_samplerate:48000;audio_stream_sample_type:float32;audio_stream_channels:2;audio_stream_samples:2048;\
            tx_stream_audio_buffering:50;start;ready;";
    out
}

/// What a command asks.
#[derive(Debug, PartialEq)]
pub enum Ask {
    /// A change for the browser; `then` names the notification to send once done (the program waits for it).
    Change(Op, &'static str),
    /// A notification to send back now (a question, or a setting answered with what it is).
    Tell(String),
    /// The state's own notification for a key (a question).
    State(&'static str),
    /// A spot for the panadapter (or one gone, or all of them).
    Spot(pb::Spot),
    AudioStart,
    AudioStop,
    Channels(u32),
    /// I/Q's rate: one asked (any number: not one of the four is answered with the rate it stays), or the question.
    IqRate(Option<i64>),
    IqStart,
    IqStop,
    /// The DDS (I/Q's centre, Hz), or the question.
    Dds(Option<i64>),
    Nothing,
}

/// One command (`name:args`, its `;` off). Unknown ones are ignored, as the protocol says.
pub fn command(c: &str) -> Ask {
    let c = c.trim();
    let (name, args) = match c.split_once(':') {
        Some((n, a)) => {
            (n.trim().to_ascii_lowercase(), a.split(',').map(|x| x.trim().to_ascii_lowercase()).collect::<Vec<_>>())
        }
        None => (c.to_ascii_lowercase(), vec![]),
    };
    let arg = |i: usize| args.get(i).map(String::as_str);
    let truth = |i: usize| match arg(i) {
        Some("true" | "1") => Some(true),
        Some("false" | "0") => Some(false),
        _ => None,
    };
    let int = |i: usize| arg(i).and_then(|x| x.parse::<i64>().ok());
    // Spots (no transceiver argument): SPOT:call,mode,freq,argb,text (the text may hold commas);
    // SPOT_DELETE:call; SPOT_CLEAR.
    let tci_spot = |call: &str, remove: bool| pb::Spot {
        source: "tci".into(),
        call: call.trim().to_ascii_uppercase(),
        remove,
        ..Default::default()
    };
    match name.as_str() {
        "spot" => {
            let raw: Vec<&str> = c.split_once(':').map(|(_, a)| a.splitn(5, ',').collect()).unwrap_or_default();
            let hz =
                raw.get(2).and_then(|x| x.trim().parse::<u64>().ok()).filter(|&h| (1_000..=500_000_000).contains(&h));
            let call = raw.first().map(|x| x.trim()).unwrap_or("");
            return match hz {
                Some(hz)
                    if !call.is_empty()
                        && call.len() <= 20
                        && call.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'/') =>
                {
                    Ask::Spot(pb::Spot {
                        hz,
                        mode: raw.get(1).map_or(String::new(), |m| m.trim().to_ascii_uppercase()),
                        argb: raw.get(3).and_then(|x| x.trim().parse::<u32>().ok()).unwrap_or(0),
                        comment: raw.get(4).map_or(String::new(), |t| t.trim().chars().take(120).collect()),
                        time_ms: std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map_or(0, |d| d.as_millis() as i64),
                        ..tci_spot(call, false)
                    })
                }
                _ => Ask::Nothing,
            };
        }
        "spot_delete" => {
            return arg(0).filter(|c| !c.is_empty()).map_or(Ask::Nothing, |c| Ask::Spot(tci_spot(c, true)));
        }
        "spot_clear" => return Ask::Spot(tci_spot("", true)),
        _ => {}
    }
    // (one transceiver: trx 0)
    if !matches!(
        name.as_str(),
        "audio_samplerate"
            | "audio_stream_channels"
            | "audio_stream_sample_type"
            | "iq_samplerate"
            | "start"
            | "stop"
            | "ready"
    ) && arg(0).is_some_and(|t| t != "0")
    {
        return Ask::Nothing;
    }
    match name.as_str() {
        "vfo" => match (int(1), int(2)) {
            (Some(ch @ 0..=1), Some(hz)) if (0.0..=crate::cat::MAX_HZ).contains(&(hz as f64)) => {
                Ask::Change(Op::Freq(pb::CatFreq { tx: ch == 1, hz: hz as u64 }), if ch == 1 { "vfo1" } else { "vfo0" })
            }
            (Some(1), None) => Ask::State("vfo1"),
            (Some(0), None) => Ask::State("vfo0"),
            _ => Ask::Nothing,
        },
        "modulation" => match arg(1) {
            Some(m) => hamlib_mode(m).map_or(Ask::Nothing, |h| {
                Ask::Change(Op::Mode(pb::CatMode { tx: false, mode: h.into(), passband: 0 }), "modulation")
            }),
            None => Ask::State("modulation"),
        },
        "trx" => match truth(1) {
            Some(true) if arg(2) == Some("tci") => Ask::Change(Op::TciPtt(true), "trx"),
            Some(on) => Ask::Change(Op::Ptt(on), "trx"),
            None => Ask::State("trx"),
        },
        "tune" => truth(1).map_or(Ask::State("tune"), |on| Ask::Change(Op::Tune(on), "tune")),
        "split_enable" => truth(1).map_or(Ask::State("split_enable"), |on| Ask::Change(Op::Split(on), "split_enable")),
        "rit_enable" => match truth(1) {
            Some(false) => Ask::Change(Op::RitHz(0), "rit_enable"),
            Some(true) => Ask::State("rit_enable"),
            None => Ask::State("rit_enable"),
        },
        "xit_enable" => match truth(1) {
            Some(false) => Ask::Change(Op::XitHz(0), "xit_enable"),
            _ => Ask::State("xit_enable"),
        },
        "rit_offset" => int(1)
            .filter(|v| v.abs() <= 9999)
            .map_or(Ask::State("rit_offset"), |v| Ask::Change(Op::RitHz(v as i32), "rit_offset")),
        "xit_offset" => int(1)
            .filter(|v| v.abs() <= 9999)
            .map_or(Ask::State("xit_offset"), |v| Ask::Change(Op::XitHz(v as i32), "xit_offset")),
        "rx_filter_band" => match (int(1), int(2)) {
            (Some(lo), Some(hi)) if lo < hi && lo.abs() <= 12_000 && hi.abs() <= 12_000 => {
                Ask::Change(Op::Filter(pb::CatFilter { low_hz: lo as i32, high_hz: hi as i32 }), "rx_filter_band")
            }
            _ => Ask::State("rx_filter_band"),
        },
        "audio_start" => Ask::AudioStart,
        "audio_stop" => Ask::AudioStop,
        // Only 48 kHz float32: a request for another is answered with what it is.
        "audio_samplerate" => Ask::Tell("audio_samplerate:48000;".into()),
        "audio_stream_sample_type" => Ask::Tell("audio_stream_sample_type:float32;".into()),
        "audio_stream_channels" => match int(0) {
            Some(n @ 1..=2) => Ask::Channels(n as u32),
            _ => Ask::Tell("audio_stream_channels:2;".into()),
        },
        "iq_samplerate" => Ask::IqRate(int(0)),
        "iq_start" => Ask::IqStart,
        "iq_stop" => Ask::IqStop,
        "dds" => match int(1) {
            Some(hz) if (0.0..=crate::cat::MAX_HZ).contains(&(hz as f64)) => Ask::Dds(Some(hz)),
            _ => Ask::Dds(None),
        },
        "rx_enable" => Ask::Tell("rx_enable:0,true;".into()),
        "trx_count" => Ask::Tell("trx_count:1;".into()),
        _ => Ask::Nothing,
    }
}

// ---------------------------------------------------------------------------------------------------------------

/// The TCI port, switched on and off from the pages (kept in the database; on unless switched off). Off closes the
/// listener and every program connected with it.
pub struct Tci {
    addr: Option<SocketAddr>,
    on: watch::Sender<bool>,
    status: watch::Sender<pb::TciStatus>,
    db: Arc<station::Db>,
    /// Where its on/off is kept (each radio's own).
    setting: parking_lot::Mutex<String>,
}

/// Before TCI was each radio's: one switch for all, the default for a radio's own.
const SETTING: &str = "tci.on";

impl Tci {
    /// One radio's TCI: `addr` to listen on (None: the server was started without TCI, and the pages can't switch
    /// it on), its programs acting through `hub` (the radio's CAT), switched on and off as `setting` keeps.
    pub fn start(
        addr: Option<SocketAddr>,
        setting: String,
        hub: Arc<CatHub>,
        db: Arc<station::Db>,
        stopping: watch::Receiver<bool>,
    ) -> Arc<Tci> {
        let on = db.setting(&setting).or_else(|| db.setting(SETTING)).is_none_or(|v| v != "0");
        let status = pb::TciStatus {
            available: addr.is_some(),
            on,
            address: addr.map(|a| format!("ws://{a}")).unwrap_or_default(),
            ..Default::default()
        };
        let t = Arc::new(Tci {
            addr,
            on: watch::channel(on).0,
            status: watch::channel(status).0,
            db,
            setting: setting.into(),
        });
        if let Some(a) = addr {
            tokio::spawn(supervise(t.clone(), a, hub, stopping));
        }
        t
    }

    /// One that never listens (tests of what routes to it).
    pub fn idle(addr: Option<SocketAddr>, db: Arc<station::Db>) -> Arc<Tci> {
        let status = pb::TciStatus {
            available: addr.is_some(),
            address: addr.map(|a| format!("ws://{a}")).unwrap_or_default(),
            ..Default::default()
        };
        Arc::new(Tci {
            addr,
            on: watch::channel(false).0,
            status: watch::channel(status).0,
            db,
            setting: Default::default(),
        })
    }

    /// Its radio's MAC address changed: its on/off is kept there from now on.
    pub fn kept_as(&self, setting: String) {
        *self.setting.lock() = setting;
    }

    /// Switch it on or off (and keep that).
    pub fn set(&self, on: bool) -> Result<(), &'static str> {
        if self.addr.is_none() {
            return Err("the server was started without TCI (--tci off)");
        }
        self.db.set_setting(&self.setting.lock().clone(), Some(if on { "1" } else { "0" }));
        if *self.on.borrow() != on {
            tracing::info!(
                "TCI on {} switched {} from a page",
                self.addr.map(|a| a.to_string()).unwrap_or_default(),
                if on { "on" } else { "off" }
            );
        }
        self.on.send_replace(on);
        Ok(())
    }

    /// Its state, now and as it changes.
    pub fn watch(&self) -> watch::Receiver<pb::TciStatus> {
        self.status.subscribe()
    }

    fn update(&self, f: impl FnOnce(&mut pb::TciStatus)) {
        self.status.send_if_modified(|s| {
            let old = s.clone();
            f(s);
            *s != old
        });
    }
}

/// Listen while switched on (and try again every few seconds while the port can't be had).
async fn supervise(t: Arc<Tci>, addr: SocketAddr, hub: Arc<CatHub>, mut stopping: watch::Receiver<bool>) {
    let mut on = t.on.subscribe();
    loop {
        if *stopping.borrow() {
            return;
        }
        let want = *on.borrow_and_update();
        t.update(|s| s.on = want);
        if !want {
            tokio::select! {
                r = on.changed() => if r.is_err() { return },
                _ = stopping.changed() => return,
            }
            continue;
        }
        match TcpListener::bind(addr).await {
            Ok(l) => {
                if !addr.ip().is_loopback() {
                    tracing::warn!("TCI on {addr}: it has no sign-in, so anyone who reaches it can tune and transmit");
                }
                tracing::info!("TCI on ws://{addr}");
                t.update(|s| {
                    s.listening = true;
                    s.error.clear();
                });
                let open = Arc::new(std::sync::atomic::AtomicUsize::new(0));
                let router =
                    Router::new().route("/", get(upgrade)).with_state((hub.clone(), open, t.clone(), on.clone()));
                let (mut off, mut st) = (on.clone(), stopping.clone());
                let _ = axum::serve(l, router.into_make_service_with_connect_info::<SocketAddr>())
                    .with_graceful_shutdown(async move {
                        tokio::select! {
                            _ = async { let _ = off.wait_for(|v| !*v).await; } => {}
                            _ = st.changed() => {}
                        }
                    })
                    .await;
                t.update(|s| s.listening = false);
                if !*stopping.borrow() {
                    tracing::info!("TCI off");
                }
            }
            Err(e) => {
                tracing::warn!("TCI: can't listen on {addr} ({e}); is another TCI server running?");
                t.update(|s| {
                    s.listening = false;
                    s.error = format!("can't listen on {addr}: {e}");
                });
                tokio::select! {
                    _ = on.changed() => {}
                    _ = stopping.changed() => return,
                    _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                }
            }
        }
    }
}

type St = (Arc<CatHub>, Arc<std::sync::atomic::AtomicUsize>, Arc<Tci>, watch::Receiver<bool>);

async fn upgrade(
    ws: WebSocketUpgrade,
    headers: HeaderMap,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<SocketAddr>,
    State((hub, open, tci, on)): State<St>,
) -> Response {
    // Browsers send an Origin (programs don't): a page elsewhere must not reach the transmitter through this.
    if let Some(o) = headers.get(header::ORIGIN).and_then(|o| o.to_str().ok()) {
        let host = o.split("://").nth(1).unwrap_or("").split([':', '/']).next().unwrap_or("");
        if !matches!(host, "localhost" | "127.0.0.1" | "[::1]") {
            tracing::warn!("TCI: a web page ({o}) refused");
            return StatusCode::FORBIDDEN.into_response();
        }
    }
    if open.load(std::sync::atomic::Ordering::Relaxed) >= MAX_CONNECTIONS || !*on.borrow() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    ws.max_message_size(256 * 1024).on_upgrade(move |s| async move {
        let n = open.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        tci.update(|s| {
            s.programs = n as u32;
            s.clients.push(peer.to_string());
        });
        tracing::info!("TCI: {peer} connected");
        connection(s, &hub, on).await;
        let n = open.fetch_sub(1, std::sync::atomic::Ordering::Relaxed) - 1;
        tci.update(|s| {
            s.programs = n as u32;
            if let Some(k) = s.clients.iter().position(|c| *c == peer.to_string()) {
                s.clients.remove(k);
            }
        });
        tracing::info!("TCI: {peer} disconnected");
    })
}

/// One program, until it goes or TCI is switched off (`on` false).
async fn connection(mut ws: WebSocket, hub: &CatHub, mut on: watch::Receiver<bool>) {
    let mut watch = hub.watch();
    // (the transmitter's own state laid over the browser's: PTT told the moment the radio keys)
    let st = watch.borrow_and_update().clone().map(|s| hub.live(s));
    if ws.send(Message::Text(init_burst(st.as_ref()).into())).await.is_err() {
        return;
    }
    let mut told: Vec<(&'static str, String)> = st.as_ref().map(events).unwrap_or_default();
    let mut audio: Option<tokio::sync::broadcast::Receiver<Arc<Vec<f32>>>> = None;
    let mut buf: Vec<f32> = Vec::new();
    let mut channels = 2u32;
    // PTT held by this program, and whether with its own audio (then TX_CHRONO asks for it).
    let mut keyed = false;
    let mut tci_audio = false;
    let mut claims = Claims::default();
    let mut chrono = tokio::time::interval(Duration::from_nanos(BLOCK_FRAMES as u64 * 1_000_000_000 / RATE as u64));
    chrono.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut iq = Iq::default();
    let mut iq_tick = tokio::time::interval(Duration::from_millis(500));
    iq_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // (the radio changing hands: the program goes, its PTT released)
    let mut holder = hub.holder();
    loop {
        let iq_ready = iq.notify();
        tokio::select! {
            _ = holder.changed() => break,
            m = ws.recv() => {
                let Some(Ok(m)) = m else { break };
                match m {
                    Message::Text(t) => {
                        if t.len() > MAX_TEXT { break; }
                        let mut out = String::new();
                        for c in t.split(';').filter(|c| !c.trim().is_empty()) {
                            match command(c) {
                                Ask::Change(op, then) => {
                                    let ptt = match op { Op::Ptt(on) => Some((on, false)), Op::TciPtt(on) => Some((on, on)), _ => None };
                                    let tune = if let Op::Tune(on) = op { Some(on) } else { None };
                                    let (code, why) = hub.command(op).await;
                                    if code != 0 {
                                        tracing::info!("TCI: refused ({code}): {why}");
                                    }
                                    if let Some((on, own)) = ptt {
                                        let now = on && code == 0;
                                        if now != keyed { hub.hold(now); }
                                        keyed = now;
                                        tci_audio = now && own;
                                        if tci_audio { chrono.reset(); }
                                    }
                                    // The program waits for the notification (what it is now, done or not); and what else
                                    // the change moved, told once.
                                    // (the transmitter keys a moment after the browser says yes: PTT done is told as done,
                                    // not as the state before it, for as long as it takes to land)
                                    if code == 0 {
                                        if let Some((on, _)) = ptt { claims.set("trx", on); }
                                        if let Some(on) = tune { claims.set("tune", on); }
                                    }
                                    if let Some(s) = hub.state() {
                                        let mut now = events(&s);
                                        claims.apply(&mut now);
                                        out += &news(&told, &now, Some(then));
                                        told = now;
                                    }
                                }
                                Ask::State(k) => {
                                    if let Some(s) = hub.state()
                                        && let Some((_, e)) = events(&s).into_iter().find(|(x, _)| *x == k)
                                    {
                                        out += &e;
                                    }
                                }
                                Ask::Tell(s) => out += &s,
                                Ask::Spot(s) => {
                                    let _ = hub.command(Op::Spot(s)).await;
                                }
                                Ask::AudioStart => {
                                    if audio.is_none() { audio = Some(hub.listen()); }
                                    out += "audio_start:0;";
                                }
                                Ask::AudioStop => {
                                    if audio.take().is_some() { hub.unlisten(); }
                                    buf.clear();
                                    out += "audio_stop:0;";
                                }
                                Ask::Channels(n) => {
                                    channels = n;
                                    out += &format!("audio_stream_channels:{n};");
                                }
                                a @ (Ask::IqRate(_) | Ask::IqStart | Ask::IqStop | Ask::Dds(_)) => out += &iq.command(a, hub),
                                Ask::Nothing => {}
                            }
                        }
                        if !out.is_empty() && ws.send(Message::Text(out.into())).await.is_err() { break; }
                    }
                    Message::Binary(b) => {
                        if tci_audio && let Some(s) = tx_samples(&b) {
                            hub.tx_audio(s);
                        }
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
            r = watch.changed() => {
                if r.is_err() { break; }
                let st = watch.borrow_and_update().clone().map(|s| hub.live(s));
                let mut now: Vec<(&'static str, String)> = st.as_ref().map(events).unwrap_or_default();
                claims.apply(&mut now);
                let mut out = news(&told, &now, None);
                told = now;
                if let Some(s) = st.as_ref() {
                    out += &iq.follow(s.rx_hz, hub);
                }
                if !out.is_empty() && ws.send(Message::Text(out.into())).await.is_err() { break; }
            }
            // The transmitter changed (keyed or let go, the moment the radio says): told now, not when the browser
            // next tells the server.
            _ = hub.tx_changed() => {
                let st = watch.borrow().clone().map(|s| hub.live(s));
                let mut now: Vec<(&'static str, String)> = st.as_ref().map(events).unwrap_or_default();
                claims.apply(&mut now);
                let out = news(&told, &now, None);
                told = now;
                if !out.is_empty() && ws.send(Message::Text(out.into())).await.is_err() { break; }
            }
            a = async { audio.as_mut().unwrap().recv().await }, if audio.is_some() => {
                match a {
                    Ok(a) => buf.extend_from_slice(&a),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => buf.clear(),
                    Err(_) => { audio = None; continue; }
                }
                // (a backlog past a second: the program isn't keeping up; start again)
                if buf.len() > RATE as usize { buf.clear(); }
                let mut failed = false;
                while buf.len() >= BLOCK_FRAMES {
                    let block: Vec<f32> = buf.drain(..BLOCK_FRAMES).collect();
                    let data: Vec<f32> = if channels == 2 { block.iter().flat_map(|&v| [v, v]).collect() } else { block };
                    if ws.send(Message::Binary(frame(stream::RX_AUDIO, channels, &data).into())).await.is_err() { failed = true; break; }
                }
                if failed { break; }
            }
            _ = async { iq_ready.as_ref().unwrap().notified().await }, if iq_ready.is_some() => {
                let mut failed = false;
                for f in iq.frames() {
                    if ws.send(Message::Binary(f.into())).await.is_err() { failed = true; break; }
                }
                if failed { break; }
            }
            _ = async { let _ = on.wait_for(|v| !*v).await; } => {
                tracing::info!("TCI: switched off: the program is disconnected");
                let _ = ws.send(Message::Close(None)).await;
                break;
            }
            _ = iq_tick.tick() => {
                let out = iq.tick(hub);
                if !out.is_empty() && ws.send(Message::Text(out.into())).await.is_err() { break; }
            }
            _ = chrono.tick(), if tci_audio => {
                // "Send a block of TX audio": a block's worth of silence, as the protocol's frames carry.
                let silence = vec![0f32; BLOCK_FRAMES * channels as usize];
                if ws.send(Message::Binary(frame(stream::TX_CHRONO, channels, &silence).into())).await.is_err() { break; }
            }
        }
    }
    if audio.is_some() {
        hub.unlisten();
    }
    if keyed {
        tracing::info!("TCI: the program went with PTT on: released");
        hub.hold(false);
        let _ = hub.command(Op::Ptt(false)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// I/Q's rates: one of the four is granted; another is answered with the rate it stays, once (asked again,
    /// silence); I/Q can't start without a radio to take it from; the program's DDS stays put until the VFO moves,
    /// then follows it out of the span.
    #[test]
    fn iq_commands() {
        let hub = CatHub::new();
        let mut iq = Iq::default();
        assert_eq!(iq.command(Ask::IqRate(Some(192_000)), &hub), "iq_samplerate:192000;");
        assert_eq!(iq.command(Ask::IqRate(Some(250_000)), &hub), "iq_samplerate:192000;");
        assert_eq!(iq.command(Ask::IqRate(Some(250_000)), &hub), "");
        assert_eq!(iq.command(Ask::IqRate(None), &hub), "iq_samplerate:192000;");
        assert_eq!(iq.command(Ask::IqStart, &hub), "iq_stop:0;", "nobody serves CAT");
        assert!(!iq.on);
        assert_eq!(iq.command(Ask::Dds(Some(7_100_000)), &hub), "dds:0,7100000;");
        iq.on = true;
        assert_eq!(iq.follow(14_074_000, &hub), "", "the first VFO seen: not a move");
        assert_eq!(iq.follow(14_074_000, &hub), "", "the state changed, not the VFO");
        assert_eq!(iq.dds, Some(7_100_000));
        assert_eq!(iq.follow(14_075_000, &hub), "dds:0,14075000;", "the VFO moved, out of the span");
        assert_eq!(iq.follow(14_100_000, &hub), "", "within the span (±40 % of 192 kHz)");
        assert_eq!(iq.follow(14_160_000, &hub), "dds:0,14160000;");
        assert_eq!(iq.command(Ask::IqStop, &hub), "iq_stop:0;");
        assert!(!iq.on && iq.stopped.is_some());
    }

    fn st() -> pb::CatState {
        pb::CatState {
            on: true,
            rx_hz: 14_074_000,
            rx_mode: "PKTUSB".into(),
            tx_hz: 14_074_000,
            tx_mode: "PKTUSB".into(),
            rx_low_hz: 100,
            rx_high_hz: 3100,
            can_tx: true,
            ..Default::default()
        }
    }

    #[test]
    fn the_burst_describes_the_radio_and_ends_ready() {
        let b = init_burst(Some(&st()));
        for want in [
            "protocol:ExpertSDR3,2.0;",
            "trx_count:1;",
            "vfo:0,0,14074000;",
            "vfo:0,1,14074000;",
            "modulation:0,digu;",
            "rx_filter_band:0,100,3100;",
            "split_enable:0,false;",
            "tx_enable:0,true;",
            "audio_samplerate:48000;",
            "start;",
        ] {
            assert!(b.contains(want), "{want} in {b}");
        }
        assert!(b.ends_with("start;ready;"));
        assert!(init_burst(None).ends_with("ready;"));
    }

    #[test]
    fn a_program_is_told_what_changed_once() {
        let a = events(&st());
        let b = events(&pb::CatState { rx_hz: 7_074_000, ..st() });
        // (split off: VFO B follows A)
        assert_eq!(news(&a, &b, None), "vfo:0,0,7074000;vfo:0,1,7074000;");
        assert_eq!(news(&b, &b, None), "");
        assert_eq!(news(&b, &b, Some("trx")), "trx:0,false;");
    }

    #[test]
    fn ptt_set_is_told_as_set_until_it_lands() {
        let mut c = Claims::default();
        c.set("trx", true);
        let mut now = events(&st());
        c.apply(&mut now);
        assert!(now.iter().any(|(_, e)| e == "trx:0,true;"));
        // Landed: the claim goes, and the state speaks again.
        let mut keyed = events(&pb::CatState { ptt: true, ..st() });
        c.apply(&mut keyed);
        let mut later = events(&st());
        c.apply(&mut later);
        assert!(later.iter().any(|(_, e)| e == "trx:0,false;"));
    }

    #[test]
    fn commands() {
        assert_eq!(command("vfo:0,0,7074000"), Ask::Change(Op::Freq(pb::CatFreq { tx: false, hz: 7_074_000 }), "vfo0"));
        assert_eq!(command("VFO:0,1,7075000"), Ask::Change(Op::Freq(pb::CatFreq { tx: true, hz: 7_075_000 }), "vfo1"));
        assert_eq!(command("vfo:0,0"), Ask::State("vfo0"));
        assert_eq!(
            command("modulation:0,DIGU"),
            Ask::Change(Op::Mode(pb::CatMode { tx: false, mode: "PKTUSB".into(), passband: 0 }), "modulation")
        );
        assert_eq!(command("trx:0,true,tci"), Ask::Change(Op::TciPtt(true), "trx"));
        assert_eq!(command("trx:0,true"), Ask::Change(Op::Ptt(true), "trx"));
        assert_eq!(command("trx:0,false"), Ask::Change(Op::Ptt(false), "trx"));
        assert_eq!(command("trx:0"), Ask::State("trx"));
        assert_eq!(
            command("rx_filter_band:0,200,2800"),
            Ask::Change(Op::Filter(pb::CatFilter { low_hz: 200, high_hz: 2800 }), "rx_filter_band")
        );
        assert_eq!(command("rit_offset:0,-50"), Ask::Change(Op::RitHz(-50), "rit_offset"));
        assert_eq!(command("audio_start:0"), Ask::AudioStart);
        assert_eq!(command("audio_samplerate:12000"), Ask::Tell("audio_samplerate:48000;".into()));
        assert_eq!(command("audio_stream_channels:1"), Ask::Channels(1));
        assert_eq!(command("iq_samplerate:192000"), Ask::IqRate(Some(192_000)));
        assert_eq!(command("IQ_SAMPLERATE"), Ask::IqRate(None));
        assert_eq!(command("iq_start:0"), Ask::IqStart);
        assert_eq!(command("iq_stop:0"), Ask::IqStop);
        assert_eq!(command("dds:0,14100000"), Ask::Dds(Some(14_100_000)));
        assert_eq!(command("dds:0"), Ask::Dds(None));
        let Ask::Spot(s) = command("SPOT:dl1abc,cw,14025000,4294901760,599, tnx") else { panic!() };
        assert_eq!(
            (s.call.as_str(), s.mode.as_str(), s.hz, s.argb, s.comment.as_str(), s.remove),
            ("DL1ABC", "CW", 14_025_000, 0xFFFF_0000, "599, tnx", false)
        );
        assert!(matches!(command("spot_delete:dl1abc"), Ask::Spot(s) if s.call == "DL1ABC" && s.remove));
        assert!(matches!(command("spot_clear"), Ask::Spot(s) if s.call.is_empty() && s.remove));
        assert_eq!(command("spot:,cw,14025000,0,x"), Ask::Nothing);
        assert_eq!(command("spot:dl1abc,cw,abc,0,x"), Ask::Nothing);
        // Another transceiver, nonsense, unknown commands: ignored.
        for c in [
            "vfo:1,0,7074000",
            "vfo:0,0,abc",
            "vfo:0,2,7074000",
            "vfo:0,0,99999999999",
            "modulation:0,wfm",
            "rx_filter_band:0,3000,100",
            "trx:0,maybe,tci",
            "iq_start:1",
            "bogus",
        ] {
            let a = command(c);
            assert!(matches!(a, Ask::Nothing | Ask::State(_)), "{c}: {a:?}");
        }
    }

    #[test]
    fn audio_frames_both_ways() {
        let f = frame(stream::RX_AUDIO, 2, &[0.5, 0.5, -0.25, -0.25]);
        assert_eq!(f.len(), 64 + 16);
        assert_eq!(u32::from_le_bytes(f[4..8].try_into().unwrap()), 48_000);
        assert_eq!(u32::from_le_bytes(f[20..24].try_into().unwrap()), 4);
        assert_eq!(u32::from_le_bytes(f[24..28].try_into().unwrap()), stream::RX_AUDIO);
        // A program's TX audio: stereo float32 to mono; int16; not TX audio, another rate: refused.
        let mut tx = frame(stream::TX_AUDIO, 2, &[0.5, 0.3, 2.0, 2.0]);
        assert_eq!(tx_samples(&tx), Some(vec![0.4, 1.0]));
        tx[8..12].copy_from_slice(&stream::INT16.to_le_bytes());
        tx.truncate(64);
        tx[20..24].copy_from_slice(&2u32.to_le_bytes());
        tx.extend_from_slice(&16_384i16.to_le_bytes());
        tx.extend_from_slice(&(-16_384i16).to_le_bytes());
        assert_eq!(tx_samples(&tx), Some(vec![0.0]));
        assert_eq!(tx_samples(&frame(stream::TX_CHRONO, 2, &[0.0; 4])), None);
        let mut r = frame(stream::TX_AUDIO, 1, &[0.1]);
        r[4..8].copy_from_slice(&44_100u32.to_le_bytes());
        assert_eq!(tx_samples(&r), None);
        assert_eq!(tx_samples(&[0u8; 10]), None);
    }

    #[test]
    fn the_hubs_audio_is_raised_to_48k() {
        let hub = CatHub::new();
        let mut rx = hub.listen();
        hub.audio(&[0.5; 200], 24_000, 1);
        let a = rx.try_recv().unwrap();
        assert_eq!(a.len(), 400);
        // (DC through: unity once the filter has filled)
        assert!(a[100..].iter().all(|v| (v - 0.5).abs() < 0.01), "{:?}", &a[100..110]);
        hub.audio(&[0.2, 0.4], 48_000, 2); // stereo → mono, 48 kHz as it is
        assert!((rx.try_recv().unwrap()[0] - 0.3).abs() < 1e-6);
        hub.unlisten();
    }

    /// A tone's level through, and its image's.
    fn through(up: usize, rate: f64, f: f64) -> (f64, f64) {
        let mut u = Upsampler::new(up);
        let x: Vec<f32> = (0..4800).map(|n| (2.0 * std::f64::consts::PI * f * n as f64 / rate).sin() as f32).collect();
        let y = u.run(&x);
        let out = rate * up as f64;
        let level = |g: f64| {
            let (mut c, mut s) = (0.0, 0.0);
            for (n, &v) in y[4800..].iter().enumerate() {
                let p = 2.0 * std::f64::consts::PI * g * (n + 4800) as f64 / out;
                c += v as f64 * p.cos();
                s += v as f64 * p.sin();
            }
            20.0 * (2.0 * (c * c + s * s).sqrt() / (y.len() - 4800) as f64).log10()
        };
        (level(f), level(rate - f))
    }

    #[test]
    fn the_upsampler_passes_the_band_and_stops_the_images() {
        for (up, rate) in [(4, 12_000.0), (2, 24_000.0)] {
            for f in [300.0, 1500.0, 3000.0, 0.3 * rate] {
                let (pass, image) = through(up, rate, f);
                assert!(pass.abs() < 0.2, "{up}× {f} Hz: {pass:.2} dB");
                assert!(image < -70.0, "{up}× {f} Hz: image {image:.1} dB");
            }
        }
    }
}
