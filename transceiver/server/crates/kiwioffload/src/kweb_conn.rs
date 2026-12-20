//! One listener's WebSocket to kweb, shared by [`crate::KwebWaterfall`] (waterfall only) and [`crate::KwebAudio`]
//! (a VFO's audio, its meter, and the waterfall on the same connection, as kweb's own page has them).
//!
//! The connection runs on a thread: commands (JSON text, as the page sends them) go out between reads; rows are
//! applied with [`RowDecoder`] and audio frames decoded with [`AudioDecoder`] on that thread, so the events carry
//! finished rows and samples. Each owner turns the common events into its own (`conv`).

use crate::Error;
use crate::identify::USER_AGENT;
use crate::kweb::{
    self, Applied, DEFAULT_TOP_HZ, KwebStats, MAX_PX, RowDecoder, ServerText, View, Zoom, clamp_view, view_for,
};
use crate::kweb_audio::{AudioDecoder, AudioStats, AudioStatus, KwebAudioEvent, Note, VfoSettings, parse_meters};
use crate::net::resolve;
use crossbeam_channel::{Receiver, Sender, TrySendError, bounded, unbounded};
use parking_lot::{Mutex, MutexGuard};
use serde_json::Value;
use std::io::{self, ErrorKind};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tungstenite::client::IntoClientRequest;
use tungstenite::http::HeaderValue;
use tungstenite::{HandshakeError, Message, WebSocket};

/// How long after a `vfo` message the statuses are taken as not having seen it yet (kweb answers a command with a
/// status within about 50 ms).
pub(crate) const VFO_SETTLE: Duration = Duration::from_millis(300);

#[derive(Clone, Debug)]
pub(crate) struct CoreOptions {
    pub timeout: Duration,
    pub data_timeout: Duration,
    pub capacity: usize,
    pub waterfall: bool,
    pub audio: bool,
}

/// What the client believes its VFO is: kweb's last status, with what was sent since laid over it.
#[derive(Clone, Debug, Default)]
pub(crate) struct VfoTrack {
    pub settings: Option<VfoSettings>,
    pub t_sent: Option<Instant>,
}

#[derive(Default)]
pub(crate) struct State {
    pub status: Option<AudioStatus>,
    pub zoom: Option<Arc<Zoom>>,
    pub view: Option<View>,
    pub closed: Option<Error>,
    pub stats: KwebStats,
    pub audio: AudioStats,
    pub meter: Option<crate::kweb_audio::Meter>,
    pub vfo: VfoTrack,
}

pub(crate) struct Shared {
    stop: AtomicBool,
    pub state: Mutex<State>,
}

pub(crate) type Conv<E> = fn(KwebAudioEvent) -> Option<E>;

/// The query the page sends with its boxes: `nowf` (waterfall off) before `noaudio` (audio off).
pub(crate) fn ws_path(waterfall: bool, audio: bool) -> String {
    let q: Vec<&str> = [(!waterfall).then_some("nowf"), (!audio).then_some("noaudio")].into_iter().flatten().collect();
    if q.is_empty() { "/ws".to_string() } else { format!("/ws?{}", q.join("&")) }
}

pub(crate) fn url_host(host: &str) -> String {
    let h = host.trim_start_matches('[').trim_end_matches(']');
    if h.contains(':') { format!("[{h}]") } else { h.to_string() }
}

/// A listener on kweb.
pub(crate) struct Core<E> {
    shared: Arc<Shared>,
    events: Receiver<E>,
    cmds: Sender<String>,
    thread: Option<JoinHandle<()>>,
}

impl<E: Send + 'static> Core<E> {
    /// Join kweb at host:web_port and wait for its first status (or "full", or nothing).
    pub fn connect(host: &str, web_port: u16, opts: CoreOptions, conv: Conv<E>) -> Result<Core<E>, Error> {
        let addrs: Vec<SocketAddr> = resolve(host, web_port)?;
        let mut last = String::from("no address");
        let mut tcp = None;
        for a in &addrs {
            match TcpStream::connect_timeout(a, opts.timeout) {
                Ok(s) => {
                    tcp = Some(s);
                    break;
                }
                Err(e) => last = e.to_string(),
            }
        }
        let Some(tcp) = tcp else {
            return Err(Error::Unreachable(format!("could not connect to {host}:{web_port} ({last})")));
        };
        let _ = tcp.set_nodelay(true);
        tcp.set_read_timeout(Some(opts.timeout)).map_err(io_err)?;
        tcp.set_write_timeout(Some(opts.timeout)).map_err(io_err)?;
        let url = format!("ws://{}:{web_port}{}", url_host(host), ws_path(opts.waterfall, opts.audio));
        let mut req = url.into_client_request().map_err(|e| Error::BadAddress(format!("{host}: {e}")))?;
        req.headers_mut().insert("User-Agent", HeaderValue::from_static(USER_AGENT));
        let mut ws = match tungstenite::client(req, tcp) {
            Ok((ws, _)) => ws,
            Err(HandshakeError::Interrupted(_)) => {
                return Err(Error::NotKweb("no answer to the WebSocket request".into()));
            }
            Err(HandshakeError::Failure(e)) => return Err(handshake_error(e)),
        };
        // kweb's first words: its status (it takes this listener), or "full" and a close. What comes before the
        // status (the zoom message and notes from joining its default source and adding the first VFO) is kept for
        // the events.
        let t_end = Instant::now() + opts.timeout;
        let mut early: Vec<Value> = Vec::new();
        let first = loop {
            if Instant::now() >= t_end {
                return Err(Error::NotKweb("no status came after joining".into()));
            }
            match ws.read() {
                Ok(Message::Text(t)) => {
                    let Some(v) = serde_json::from_str::<Value>(t.as_str()).ok().filter(|v| v.get("t").is_some())
                    else {
                        return Err(Error::NotKweb("its first message is not kweb's".into()));
                    };
                    match kweb::parse_value(&v) {
                        Some(ServerText::Status(_)) => break v,
                        Some(ServerText::Full(n)) => {
                            let _ = ws.close(None);
                            return Err(Error::Full(n));
                        }
                        Some(_) => early.push(v),
                        None => return Err(Error::NotKweb("its first message is not kweb's".into())),
                    }
                }
                Ok(Message::Close(f)) => {
                    return Err(Error::Closed(f.map(|f| f.reason.to_string()).unwrap_or_default()));
                }
                // (an audio frame or a row before the status: not expected, and nothing to apply it to yet)
                Ok(_) => {}
                Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    return Err(Error::NotKweb("no status came after joining".into()));
                }
                Err(e) => return Err(read_error(e)),
            }
        };
        ws.get_mut().set_read_timeout(Some(Duration::from_millis(20))).map_err(io_err)?;
        let shared = Arc::new(Shared { stop: AtomicBool::new(false), state: Mutex::new(State::default()) });
        let (tx, events) = bounded(opts.capacity.max(16));
        let (cmds, cmd_rx) = unbounded();
        // the page's first message on opening: its tab shown
        cmds.send(kweb::vis_json(true)).ok();
        let mut conn = Conn {
            ws,
            shared: shared.clone(),
            tx,
            conv,
            cmds: cmd_rx,
            rows: RowDecoder::new(),
            audio: opts.audio.then(AudioDecoder::new),
            data_timeout: opts.data_timeout,
        };
        for v in early.iter().chain([&first]) {
            conn.text_value(v);
        }
        let thread = std::thread::Builder::new()
            .name("kiwioffload-kweb".into())
            .spawn(move || conn.run())
            .map_err(|e| Error::Closed(e.to_string()))?;
        Ok(Core { shared, events, cmds, thread: Some(thread) })
    }

    pub fn events(&self) -> Receiver<E> {
        self.events.clone()
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.shared.state.lock()
    }

    pub fn closed(&self) -> Option<Error> {
        self.shared.state.lock().closed.clone()
    }

    /// The band's top and the narrowest span, as the latest status gives them.
    fn limits(&self) -> (f64, f64) {
        let st = self.shared.state.lock();
        st.status.as_ref().map_or((DEFAULT_TOP_HZ, 50e3), |s| (s.base.top_hz, s.base.min_span_hz))
    }

    pub fn set_view(&self, center_hz: f64, span_hz: f64, width_px: u32) -> Result<View, Error> {
        if !(center_hz.is_finite() && span_hz.is_finite()) {
            return Err(Error::BadAddress("the view's centre and span must be numbers".into()));
        }
        let (top, min) = self.limits();
        self.send_view(view_for(center_hz, span_hz, width_px, top, min))
    }

    pub fn set_edges(&self, f0: f64, f1: f64, width_px: u32) -> Result<View, Error> {
        if !(f0.is_finite() && f1.is_finite()) {
            return Err(Error::BadAddress("the view's edges must be numbers".into()));
        }
        let (top, min) = self.limits();
        let (a, b) = clamp_view(f0, f1, top, min);
        self.send_view(View { f0: a, f1: b, px: width_px.clamp(1, MAX_PX) })
    }

    fn send_view(&self, v: View) -> Result<View, Error> {
        {
            let mut st = self.shared.state.lock();
            if let Some(e) = &st.closed {
                return Err(e.clone());
            }
            if st.view == Some(v) {
                return Ok(v);
            }
            st.view = Some(v);
        }
        self.send(kweb::view_json(&v))?;
        Ok(v)
    }

    pub fn send(&self, s: String) -> Result<(), Error> {
        if let Some(e) = self.shared.state.lock().closed.clone() {
            return Err(e);
        }
        if self.thread.is_none() {
            return Err(Error::NotAttached);
        }
        self.cmds.send(s).map_err(|_| Error::NotAttached)
    }

    pub fn stop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl<E> Drop for Core<E> {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Conn<E> {
    ws: WebSocket<TcpStream>,
    shared: Arc<Shared>,
    tx: Sender<E>,
    conv: Conv<E>,
    cmds: Receiver<String>,
    rows: RowDecoder,
    /// Audio asked for (joined without `noaudio`): frames are decoded, else they count as ignored.
    audio: Option<AudioDecoder>,
    data_timeout: Duration,
}

impl<E> Conn<E> {
    fn run(&mut self) {
        let mut t_last = Instant::now();
        let why = loop {
            if self.shared.stop.load(Ordering::Relaxed) {
                self.leave();
                return;
            }
            let mut sent = Ok(());
            while let Ok(s) = self.cmds.try_recv() {
                sent = self.ws.send(Message::text(s));
                if sent.is_err() {
                    break;
                }
            }
            if let Err(e) = sent {
                break read_error(e);
            }
            match self.ws.read() {
                Ok(Message::Binary(b)) => {
                    t_last = Instant::now();
                    self.binary(&b, t_last);
                }
                Ok(Message::Text(t)) => {
                    t_last = Instant::now();
                    self.text(t.as_str());
                }
                Ok(Message::Close(f)) => break Error::Closed(f.map(|f| f.reason.to_string()).unwrap_or_default()),
                Ok(_) => t_last = Instant::now(),
                Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    if t_last.elapsed() > self.data_timeout {
                        break Error::Closed(format!("nothing from kweb for {} s", self.data_timeout.as_secs_f64()));
                    }
                }
                Err(e) => break read_error(e),
            }
        };
        self.shared.state.lock().closed = Some(why.clone());
        if let Some(e) = (self.conv)(KwebAudioEvent::Closed(why)) {
            let _ = self.tx.send_timeout(e, Duration::from_secs(1));
        }
    }

    /// Our close, then kweb's answer (up to half a second), so it has dropped this listener when this returns.
    fn leave(&mut self) {
        let _ = self.ws.close(None);
        let t_end = Instant::now() + Duration::from_millis(500);
        while Instant::now() < t_end {
            match self.ws.read() {
                Ok(_) => {}
                Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(_) => break,
            }
        }
        self.shared.state.lock().closed.get_or_insert(Error::NotAttached);
    }

    /// An event out; `false` if the channel had no room.
    fn emit(&self, ev: KwebAudioEvent) -> bool {
        match (self.conv)(ev) {
            Some(e) => !matches!(self.tx.try_send(e), Err(TrySendError::Full(_))),
            None => true,
        }
    }

    fn binary(&mut self, b: &[u8], t_rx: Instant) {
        if b.first() == Some(&crate::kweb_audio::AUDIO_TYPE)
            && let Some(dec) = self.audio.as_mut()
        {
            let r = dec.decode(b, t_rx);
            let mut st = self.shared.state.lock();
            st.audio.bytes += b.len() as u64;
            match r {
                Ok(f) => {
                    st.audio.frames += 1;
                    st.audio.missed += f.missed as u64;
                    if f.vfo != crate::kweb_audio::VFO_ID {
                        // (another VFO's: this client keeps one, id 0)
                        st.audio.other_vfo += 1;
                        return;
                    }
                    drop(st);
                    if !self.emit(KwebAudioEvent::Audio(f)) {
                        self.shared.state.lock().audio.dropped += 1;
                    }
                }
                Err(_) => st.audio.malformed += 1,
            }
            return;
        }
        let zoom = self.shared.state.lock().zoom.clone();
        let r = self.rows.apply(b, zoom);
        let mut st = self.shared.state.lock();
        st.stats.bytes += b.len() as u64;
        match r {
            Applied::Row(row) => {
                st.stats.rows += 1;
                if row.full {
                    st.stats.full_rows += 1;
                } else {
                    st.stats.deltas += 1;
                }
                drop(st);
                if !self.emit(KwebAudioEvent::Row(row)) {
                    self.shared.state.lock().stats.rows_dropped += 1;
                }
            }
            Applied::DeltaDropped => st.stats.deltas_dropped += 1,
            Applied::Ignored(_) => st.stats.ignored += 1,
            Applied::Malformed => st.stats.malformed += 1,
        }
    }

    fn text(&mut self, t: &str) {
        self.shared.state.lock().stats.texts += 1;
        if let Ok(v) = serde_json::from_str::<Value>(t) {
            self.text_value(&v);
        }
    }

    /// A text message into the state (the status, the view's provider: a status carries it too, the meter, the VFO
    /// as kweb has it) and the events.
    fn text_value(&mut self, v: &Value) {
        if v.get("t").and_then(Value::as_str) == Some("m") {
            for m in parse_meters(v) {
                if m.id == crate::kweb_audio::VFO_ID {
                    self.shared.state.lock().meter = Some(m.clone());
                    self.emit(KwebAudioEvent::Meter(m));
                }
            }
            return;
        }
        let ev = match kweb::parse_value(v) {
            Some(ServerText::Status(base)) => {
                let s = AudioStatus::parse(v, *base);
                let mut st = self.shared.state.lock();
                if let Some(z) = &s.base.zoom
                    && st.zoom.as_deref() != Some(z)
                {
                    st.zoom = Some(Arc::new(z.clone()));
                }
                // kweb's VFO, unless a vfo message has gone out that this status may not have seen yet
                let settled = st.vfo.t_sent.is_none_or(|t| t.elapsed() >= VFO_SETTLE);
                if settled {
                    st.vfo.settings = s.vfo().map(|k| match &st.vfo.settings {
                        Some(sent) => sent.merged_with(k),
                        None => VfoSettings::from_state(k),
                    });
                }
                st.status = Some(s.clone());
                KwebAudioEvent::Status(Box::new(s))
            }
            Some(ServerText::Zoom(z)) => {
                self.shared.state.lock().zoom = Some(Arc::new(z.clone()));
                KwebAudioEvent::Zoom(z)
            }
            Some(ServerText::Note(n)) => KwebAudioEvent::Note(Note::new(n)),
            Some(ServerText::Full(_)) | Some(ServerText::Other(_)) | None => return,
        };
        self.emit(ev);
    }
}

fn io_err(e: io::Error) -> Error {
    Error::Unreachable(e.to_string())
}

fn handshake_error(e: tungstenite::Error) -> Error {
    match e {
        tungstenite::Error::Http(resp) => {
            let code = resp.status().as_u16();
            Error::NotKweb(format!("HTTP {code} to the WebSocket request"))
        }
        tungstenite::Error::Io(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
            Error::NotKweb("no answer to the WebSocket request".into())
        }
        // kweb's connect handler refuses past max_users + 6 connections: civetweb closes without an answer
        tungstenite::Error::Io(e) if matches!(e.kind(), ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset) => {
            Error::Refused("closed before answering: it has the most connections it keeps".into())
        }
        tungstenite::Error::Protocol(p) => {
            use tungstenite::error::ProtocolError;
            match p {
                ProtocolError::HandshakeIncomplete => {
                    Error::Refused("closed before answering: it has the most connections it keeps".into())
                }
                p => Error::NotKweb(p.to_string()),
            }
        }
        tungstenite::Error::Io(e) => Error::Unreachable(e.to_string()),
        e => Error::NotKweb(e.to_string()),
    }
}

fn read_error(e: tungstenite::Error) -> Error {
    use tungstenite::error::ProtocolError;
    match e {
        tungstenite::Error::Io(e) if e.kind() == ErrorKind::UnexpectedEof => Error::Closed(String::new()),
        tungstenite::Error::Io(e) => Error::Closed(e.to_string()),
        tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed => Error::Closed(String::new()),
        tungstenite::Error::Protocol(ProtocolError::ResetWithoutClosingHandshake) => Error::Closed(String::new()),
        e => Error::Closed(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_as_the_page_connects() {
        assert_eq!(ws_path(true, false), "/ws?noaudio");
        assert_eq!(ws_path(false, false), "/ws?nowf&noaudio");
        assert_eq!(ws_path(true, true), "/ws");
        assert_eq!(ws_path(false, true), "/ws?nowf");
        assert_eq!(url_host("::1"), "[::1]");
        assert_eq!(url_host("[::1]"), "[::1]");
        assert_eq!(url_host("kiwi.local"), "kiwi.local");
    }
}
