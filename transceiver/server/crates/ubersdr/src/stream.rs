use crate::admit::first_line;
use crate::v4::{self, OpusV4Decoder, PcmV4Decoder};
use crate::{Error, USER_AGENT, decode_pcm_zstd, http, pcm::Packet};
use serde_json::{Map, Value, json};
use std::io::{self, ErrorKind};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tungstenite::client::IntoClientRequest;
use tungstenite::http::HeaderValue;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Connector, HandshakeError, Message, WebSocket};

/// The audio protocol version asked for: the change-tracked header and the predictive codec (or Opus). A server
/// too old for it answers with version 1 zstd frames, which are still read.
const VERSION: u32 = 4;

/// The narrowest reduced-depth IQ margin the server honours, in dB (how far under the band's noise floor the
/// quantisation floor stays).
pub const MARGIN_MIN_DB: u32 = 10;
/// The widest; past it every packet comes back bit for bit anyway.
pub const MARGIN_MAX_DB: u32 = 60;
/// What an IQ session asks for until told otherwise: the added noise lifts the floor by about what a meter
/// resolves (0.14 dB).
pub const MARGIN_DEFAULT_DB: u32 = 15;

/// How the audio comes.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamOptions {
    /// Opus for demodulated audio (IQ always comes lossless, whatever is asked).
    pub opus: bool,
    /// The reduced-depth IQ margin in dB, 0 lossless; held to 10–60.
    pub iq_margin_db: u32,
}

impl Default for StreamOptions {
    fn default() -> Self {
        StreamOptions {
            opus: false,
            iq_margin_db: MARGIN_DEFAULT_DB,
        }
    }
}
/// A stalled write gives up after this; the server allows itself 10 s too.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// Where to listen.
#[derive(Clone, Debug, PartialEq)]
pub struct Tuning {
    pub frequency_hz: u64,
    /// usb, lsb, cwu, cwl, am, sam, fm, nfm, or IQ: iq (12 kHz), iq48, iq96, iq192, iq384.
    pub mode: String,
    /// The passband's edges relative to the carrier, in Hz (not sent in IQ modes, which keep their own).
    pub low_hz: i32,
    pub high_hz: i32,
}

/// The receiver's AGC for this session.
#[derive(Clone, Debug, PartialEq)]
pub struct Agc {
    pub enable: bool,
    /// Seconds, 0–10.
    pub hang_time: f32,
    /// dB/s, 1–100.
    pub recovery_rate: f32,
    /// dB below the headroom, -30–0.
    pub threshold: f32,
}

/// Something from the audio socket.
#[derive(Debug)]
pub enum Event {
    Audio(Packet),
    /// The server's status after a tune: frequency, mode, sample rate, channels, AGC.
    Status(Value),
    /// The answer to `ping` (it carries the server's clock as `serverTimeNs`, not kept here).
    Pong,
    /// Any other message: `squelch_updated`, `agc_updated`, `agc_state`, ...
    Other(Value),
}

/// The audio websocket.
pub struct AudioStream {
    ws: WebSocket<MaybeTlsStream<TcpStream>>,
    /// Version 1–3 zstd frames (a server older than version 4): the last full header's rate and channels.
    format: Option<(u32, u8)>,
    /// Version 4: lossless frames and Opus frames, each with its own header state, as the server keeps them.
    pcm: PcmV4Decoder,
    opus: OpusV4Decoder,
    /// The mode as last tuned, and the margin asked for and the one the server holds.
    mode: String,
    margin_db: u32,
    sent_margin: u32,
    bytes: u64,
}

impl AudioStream {
    /// Opens `ws[s]://.../ws?frequency&mode&format&version=4&user_session_id[&passband][&password][&min_margin]`
    /// (see `ws_url`). `admit` must have been called for `session_id` first. A refusal before the socket is up is
    /// `Error::Refused` with the HTTP status; most refusals come after it, from `next`.
    pub fn open(
        base: &str,
        session_id: &str,
        password: Option<&str>,
        t: &Tuning,
        o: &StreamOptions,
    ) -> Result<AudioStream, Error> {
        let url = ws_url(base, session_id, password, t, o)?;
        Ok(AudioStream {
            ws: connect(&url)?,
            format: None,
            pcm: PcmV4Decoder::new(),
            opus: OpusV4Decoder::new(),
            mode: t.mode.clone(),
            margin_db: clamp_margin(o.iq_margin_db),
            // what the URL carried is what the server holds
            sent_margin: margin_to_wire(&t.mode, o.iq_margin_db),
            bytes: 0,
        })
    }

    /// Bytes of audio frames received so far.
    pub fn bytes_received(&self) -> u64 {
        self.bytes
    }

    /// The next event, waiting at most `timeout` (Ok(None) when nothing came, so the caller can send commands
    /// between). `Error::Closed` ends the stream. `Error::Refused` is the server's error message: fatal before the
    /// first audio (the server closes after it), only a rejected command after. `Error::Protocol` is one packet
    /// that could not be read; the stream goes on.
    pub fn next(&mut self, timeout: Duration) -> Result<Option<Event>, Error> {
        if let Err(e) = self.set_read_timeout(timeout) {
            return Err(Error::Closed(e.to_string()));
        }
        loop {
            match self.ws.read() {
                Ok(Message::Binary(b)) => {
                    self.bytes += b.len() as u64;
                    return self.audio(&b).map(|p| Some(Event::Audio(p)));
                }
                Ok(Message::Text(t)) => return server_message(t.as_str()).map(Some),
                Ok(Message::Close(frame)) => {
                    // the socket has queued its answer; send it, so the server is not left waiting for it
                    let _ = self.ws.flush();
                    return Err(Error::Closed(frame.map_or(String::new(), |f| f.reason.to_string())));
                }
                // pings are answered by the socket itself
                Ok(_) => continue,
                Err(e) => return read_error(e),
            }
        }
    }

    /// Retunes: `{"type":"tune",...}` (the passband left out in IQ modes). The server answers with a status, or
    /// an error if it will not. Into an IQ mode, the margin goes first when the server's is not the one wanted, so
    /// the first IQ packet already has it.
    pub fn tune(&mut self, t: &Tuning) -> Result<(), Error> {
        self.mode = t.mode.clone();
        self.send_margin()?;
        self.send(tune_message(t))
    }

    /// The reduced-depth IQ margin in dB, 0 lossless (held to 10–60). Sent as `set_min_margin` only in an IQ mode
    /// and only when it changes what the server holds; otherwise kept for the next tune into IQ. No reconnect: the
    /// shift travels in every packet.
    pub fn set_iq_margin(&mut self, db: u32) -> Result<(), Error> {
        self.margin_db = clamp_margin(db);
        self.send_margin()
    }

    fn send_margin(&mut self) -> Result<(), Error> {
        let want = margin_to_wire(&self.mode, self.margin_db);
        if !is_iq_mode(&self.mode) || want == self.sent_margin {
            return Ok(());
        }
        self.send(margin_message(want))?;
        self.sent_margin = want;
        Ok(())
    }

    /// One binary frame: a version 4 lossless packet by its magic, a zstd frame from a server older than version
    /// 4, and Opus otherwise (it has no magic; its first byte never exceeds 3). The server picks per packet: a
    /// session that asked for Opus gets lossless while tuned to IQ.
    fn audio(&mut self, b: &[u8]) -> Result<Packet, Error> {
        if v4::starts_with(b, v4::MAGIC) {
            return self.pcm.decode(b);
        }
        if v4::starts_with(b, v4::ZSTD_MAGIC) {
            let p = decode_pcm_zstd(b, self.format)?;
            self.format = Some((p.rate, p.channels));
            return Ok(p);
        }
        self.opus.decode(b)
    }

    /// `{"type":"set_agc",...}`, the values held to the ranges the server accepts.
    pub fn set_agc(&mut self, a: &Agc) -> Result<(), Error> {
        self.send(agc_message(a))
    }

    /// `{"type":"set_squelch",...}`: opens at `open_db` SNR and closes at `close_db`; -999 is always open.
    pub fn set_squelch(&mut self, open_db: f32, close_db: f32) -> Result<(), Error> {
        self.send(squelch_message(open_db, close_db))
    }

    /// `{"type":"ping"}`: keeps an idle session alive; the answer is `Event::Pong`. Only sent when called.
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

    fn set_read_timeout(&mut self, t: Duration) -> io::Result<()> {
        set_read_timeout(&mut self.ws, t)
    }
}

/// How long a read on the socket may wait.
pub(crate) fn set_read_timeout(ws: &mut WebSocket<MaybeTlsStream<TcpStream>>, t: Duration) -> io::Result<()> {
    // zero means "never" to the socket
    let t = Some(t.max(Duration::from_millis(1)));
    match ws.get_mut() {
        MaybeTlsStream::Plain(s) => s.set_read_timeout(t),
        MaybeTlsStream::Rustls(s) => s.sock.set_read_timeout(t),
        _ => Ok(()),
    }
}

/// The socket URL for `base` (http to ws, https to wss): format opus when asked for and the mode's rate is one
/// Opus has (the server cannot build an Opus encoder at 96 kHz and up, and would then send lossless for the rest of
/// the session); the passband outside IQ; min_margin only in IQ with a margin set.
pub fn ws_url(
    base: &str,
    session_id: &str,
    password: Option<&str>,
    t: &Tuning,
    o: &StreamOptions,
) -> Result<String, Error> {
    let rest = ws_base(base)?;
    let opus = o.opus && !matches!(t.mode.as_str(), "iq96" | "iq192" | "iq384");
    let mut q = format!(
        "{rest}/ws?frequency={}&mode={}&user_session_id={}&format={}&version={VERSION}",
        t.frequency_hz,
        escape(&t.mode),
        escape(session_id),
        if opus { "opus" } else { "pcm-zstd" }
    );
    if let Some(p) = password.filter(|p| !p.is_empty()) {
        q += &format!("&password={}", escape(p));
    }
    if !is_iq_mode(&t.mode) {
        q += &format!("&bandwidthLow={}&bandwidthHigh={}", t.low_hz, t.high_hz);
    }
    let margin = margin_to_wire(&t.mode, o.iq_margin_db);
    if margin > 0 {
        q += &format!("&min_margin={margin}");
    }
    Ok(q)
}

/// A receiver's address as a socket address: http to ws, https to wss, no trailing slash.
pub(crate) fn ws_base(base: &str) -> Result<String, Error> {
    let base = base.trim().trim_end_matches('/');
    let lower = base.to_ascii_lowercase();
    if lower.starts_with("https://") {
        Ok(format!("wss://{}", &base[8..]))
    } else if lower.starts_with("http://") {
        Ok(format!("ws://{}", &base[7..]))
    } else {
        Err(Error::Http(format!("“{base}” is not a receiver's address")))
    }
}

/// The IQ modes: they keep their own passband (the server refuses edges for the wide ones), always come lossless,
/// and are the only ones a margin applies to.
pub fn is_iq_mode(mode: &str) -> bool {
    matches!(mode, "iq" | "iq48" | "iq96" | "iq192" | "iq384")
}

/// A margin the server honours unchanged: 0 lossless, else 10–60 dB.
pub fn clamp_margin(db: u32) -> u32 {
    match db {
        0 => 0,
        d => d.clamp(MARGIN_MIN_DB, MARGIN_MAX_DB),
    }
}

/// The min_margin to send for a mode: 0 (nothing) outside IQ.
pub fn margin_to_wire(mode: &str, db: u32) -> u32 {
    if is_iq_mode(mode) { clamp_margin(db) } else { 0 }
}

/// `{"type":"set_min_margin","min_margin"}`.
pub fn margin_message(db: u32) -> String {
    json!({"type": "set_min_margin", "min_margin": db}).to_string()
}

/// `{"type":"tune","frequency","mode","bandwidthLow","bandwidthHigh"}`, without the edges in IQ modes.
pub fn tune_message(t: &Tuning) -> String {
    let mut o = Map::new();
    o.insert("type".into(), "tune".into());
    o.insert("frequency".into(), t.frequency_hz.into());
    o.insert("mode".into(), t.mode.clone().into());
    if !is_iq_mode(&t.mode) {
        o.insert("bandwidthLow".into(), t.low_hz.into());
        o.insert("bandwidthHigh".into(), t.high_hz.into());
    }
    Value::Object(o).to_string()
}

/// `{"type":"set_agc","agcEnable","agcHangTime","agcRecoveryRate","agcThreshold"}`, each value held to the
/// server's range (it refuses the whole message for one out of range).
pub fn agc_message(a: &Agc) -> String {
    json!({
        "type": "set_agc",
        "agcEnable": a.enable,
        "agcHangTime": short(a.hang_time.clamp(0.0, 10.0)),
        "agcRecoveryRate": short(a.recovery_rate.clamp(1.0, 100.0)),
        "agcThreshold": short(a.threshold.clamp(-30.0, 0.0)),
    })
    .to_string()
}

/// `{"type":"set_squelch","squelchOpen","squelchClose"}`. -999 (or below) is always open and goes alone. Otherwise
/// both are held to ±50 dB and the close below the open, as the server requires; when it is not, the server's own
/// default, 2 dB below.
pub fn squelch_message(open_db: f32, close_db: f32) -> String {
    if open_db <= -998.0 || open_db.is_nan() {
        return json!({"type": "set_squelch", "squelchOpen": -999}).to_string();
    }
    let open = open_db.clamp(-50.0, 50.0);
    let mut close = close_db.clamp(-50.0, 50.0);
    if close.is_nan() || close >= open {
        close = (open - 2.0).max(-50.0);
    }
    if close >= open {
        // the open is at the very bottom: lift it so there is room below
        return json!({"type": "set_squelch", "squelchOpen": short(-48.0), "squelchClose": short(-50.0)}).to_string();
    }
    json!({"type": "set_squelch", "squelchOpen": short(open), "squelchClose": short(close)}).to_string()
}

/// An f32 as the number it was written as (1.1, not 1.100000023841858).
fn short(x: f32) -> Value {
    x.to_string().parse::<f64>().map_or(Value::Null, Value::from)
}

/// A text message from the server.
pub(crate) fn server_message(text: &str) -> Result<Event, Error> {
    let v: Value =
        serde_json::from_str(text).map_err(|_| Error::Protocol(format!("message not JSON: {}", first_line(text))))?;
    match v["type"].as_str().unwrap_or("") {
        "error" => Err(Error::Refused {
            status: v["status"].as_u64().map_or(0, |s| s.min(u16::MAX as u64) as u16),
            reason: v["error"].as_str().unwrap_or("").to_string(),
        }),
        "status" => Ok(Event::Status(v)),
        "pong" => Ok(Event::Pong),
        _ => Ok(Event::Other(v)),
    }
}

/// A socket error: a timeout is Ok(None); the end of the connection `Error::Closed`.
pub(crate) fn read_error<T>(e: tungstenite::Error) -> Result<Option<T>, Error> {
    use tungstenite::error::ProtocolError;
    match e {
        tungstenite::Error::Io(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Ok(None),
        tungstenite::Error::Io(e) if e.kind() == ErrorKind::UnexpectedEof => Err(Error::Closed(String::new())),
        tungstenite::Error::Io(e) => Err(Error::Closed(e.to_string())),
        tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed => Err(Error::Closed(String::new())),
        // UberSDR drops the connection without a close frame when it ends a session
        tungstenite::Error::Protocol(ProtocolError::ResetWithoutClosingHandshake) => Err(Error::Closed(String::new())),
        tungstenite::Error::Tls(e) => Err(Error::Closed(e.to_string())),
        e => Err(Error::Protocol(e.to_string())),
    }
}

fn connect(url: &str) -> Result<WebSocket<MaybeTlsStream<TcpStream>>, Error> {
    connect_socket(url, "audio")
}

/// Opens a websocket; `what` names it in a 404 ("has no audio socket").
pub(crate) fn connect_socket(url: &str, what: &str) -> Result<WebSocket<MaybeTlsStream<TcpStream>>, Error> {
    let mut req = url
        .into_client_request()
        .map_err(|e| Error::Http(format!("“{url}” is not usable ({e})")))?;
    req.headers_mut()
        .insert("User-Agent", HeaderValue::from_static(USER_AGENT));
    let secure = req.uri().scheme_str() == Some("wss");
    let host = req
        .uri()
        .host()
        .unwrap_or("")
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    let port = req.uri().port_u16().unwrap_or(if secure { 443 } else { 80 });
    let shown = http::host_of(url).to_string();

    let tcp = tcp_connect(&host, port, &shown)?;
    // the handshake has the same time as a request; next() sets its own after
    let _ = tcp.set_read_timeout(Some(http::TIMEOUT));
    let _ = tcp.set_write_timeout(Some(WRITE_TIMEOUT));
    let _ = tcp.set_nodelay(true);
    let connector = if secure {
        Connector::Rustls(tls_config())
    } else {
        Connector::Plain
    };
    match tungstenite::client_tls_with_config(req, tcp, None, Some(connector)) {
        Ok((ws, _)) => Ok(ws),
        Err(HandshakeError::Interrupted(_)) => Err(Error::Http(format!("no answer from {shown} (timed out)"))),
        Err(HandshakeError::Failure(e)) => Err(handshake_error(&shown, what, e)),
    }
}

/// A refusal before the upgrade: plain text from the server ("Too Many Requests - ...", "Unsupported protocol
/// version 9. ...", "Unauthorized").
fn handshake_error(shown: &str, what: &str, e: tungstenite::Error) -> Error {
    match e {
        tungstenite::Error::Http(resp) => {
            let status = resp.status().as_u16();
            let body = resp.body().as_deref().map(String::from_utf8_lossy).unwrap_or_default();
            match status {
                404 => Error::NotUberSdr(format!("{shown} has no {what} socket")),
                s => Error::Refused {
                    status: s,
                    reason: first_line(&body),
                },
            }
        }
        tungstenite::Error::Io(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
            Error::Http(format!("no answer from {shown} (timed out)"))
        }
        tungstenite::Error::Io(e) => Error::Http(format!("could not connect to {shown} ({e})")),
        tungstenite::Error::Tls(e) => Error::Http(format!("no secure connection to {shown} ({e})")),
        e => Error::Protocol(e.to_string()),
    }
}

/// Each of the host's addresses in turn, each with the request timeout.
fn tcp_connect(host: &str, port: u16, shown: &str) -> Result<TcpStream, Error> {
    let addrs = (host, port)
        .to_socket_addrs()
        .map_err(|_| Error::Http(format!("{shown} was not found")))?;
    let mut last = None;
    for a in addrs {
        match TcpStream::connect_timeout(&a, http::TIMEOUT) {
            Ok(s) => return Ok(s),
            Err(e) => last = Some(e),
        }
    }
    Err(Error::Http(match last {
        Some(e) if e.kind() == ErrorKind::TimedOut => format!("no answer from {shown} (timed out)"),
        Some(e) => format!("could not connect to {shown} ({e})"),
        None => format!("{shown} was not found"),
    }))
}

/// TLS with the public CAs, on the same crypto as the HTTP requests (aws-lc-rs).
fn tls_config() -> Arc<rustls::ClientConfig> {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let roots = rustls::RootCertStore {
                roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
            };
            let config =
                rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
                    .with_safe_default_protocol_versions()
                    .expect("the TLS provider supports TLS 1.2 and 1.3")
                    .with_root_certificates(roots)
                    .with_no_client_auth();
            Arc::new(config)
        })
        .clone()
}

/// Percent-encoding for a query value.
pub(crate) fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usb() -> Tuning {
        Tuning {
            frequency_hz: 14_074_000,
            mode: "usb".into(),
            low_hz: 50,
            high_hz: 2700,
        }
    }

    fn v(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    const ID: &str = "0e8d6e2a-3c39-4f43-9d3e-2b0f1c7e9a11";

    #[test]
    fn socket_urls() {
        let lossless = StreamOptions {
            opus: false,
            iq_margin_db: 0,
        };
        let opus = StreamOptions {
            opus: true,
            ..StreamOptions::default()
        };
        assert_eq!(
            ws_url("http://44.31.241.12:8080", ID, None, &usb(), &StreamOptions::default()).unwrap(),
            format!(
                "ws://44.31.241.12:8080/ws?frequency=14074000&mode=usb&user_session_id={ID}&format=pcm-zstd&version=4&bandwidthLow=50&bandwidthHigh=2700"
            )
        );
        assert!(
            ws_url("http://h", ID, None, &usb(), &opus)
                .unwrap()
                .contains("&format=opus&version=4&bandwidthLow=50")
        );
        let iq48 = Tuning {
            mode: "iq48".into(),
            ..usb()
        };
        assert_eq!(
            ws_url(
                "https://sdr.example.org/sdr/",
                ID,
                Some("p&w d=1"),
                &iq48,
                &StreamOptions::default()
            )
            .unwrap(),
            format!(
                "wss://sdr.example.org/sdr/ws?frequency=14074000&mode=iq48&user_session_id={ID}&format=pcm-zstd&version=4&password=p%26w%20d%3D1&min_margin=15"
            )
        );
        assert!(
            ws_url("http://h", ID, None, &iq48, &lossless)
                .unwrap()
                .ends_with("&format=pcm-zstd&version=4")
        );
        // Opus asked for in IQ still asks (the server sends lossless until the mode leaves IQ), but not where it
        // could not build an Opus encoder
        assert!(
            ws_url("http://h", ID, None, &iq48, &opus)
                .unwrap()
                .contains("&format=opus&")
        );
        let iq192 = Tuning {
            mode: "iq192".into(),
            ..usb()
        };
        let wide = StreamOptions {
            opus: true,
            iq_margin_db: 70,
        };
        assert!(
            ws_url("http://h", ID, None, &iq192, &wide)
                .unwrap()
                .ends_with("&format=pcm-zstd&version=4&min_margin=60")
        );
        let iq = Tuning {
            mode: "iq".into(),
            ..usb()
        };
        let narrow = StreamOptions {
            opus: false,
            iq_margin_db: 3,
        };
        assert!(
            ws_url("http://h", ID, None, &iq, &narrow)
                .unwrap()
                .ends_with("version=4&min_margin=10")
        );
        let lsb = Tuning {
            mode: "lsb".into(),
            low_hz: -2700,
            high_hz: -50,
            ..usb()
        };
        assert!(
            ws_url("HTTPS://h", ID, Some(""), &lsb, &StreamOptions::default())
                .unwrap()
                .ends_with("version=4&bandwidthLow=-2700&bandwidthHigh=-50")
        );
        assert!(matches!(
            ws_url("h:8080", ID, None, &usb(), &lossless),
            Err(Error::Http(_))
        ));
    }

    #[test]
    fn margins() {
        assert_eq!(
            (clamp_margin(0), clamp_margin(1), clamp_margin(15), clamp_margin(61)),
            (0, 10, 15, 60)
        );
        assert_eq!(margin_to_wire("usb", 15), 0);
        assert_eq!(margin_to_wire("iq", 15), 15);
        assert_eq!(margin_to_wire("iq384", 0), 0);
        assert_eq!(margin_to_wire("iq96", 99), 60);
        assert_eq!(
            v(&margin_message(15)),
            json!({"type": "set_min_margin", "min_margin": 15})
        );
        assert!(is_iq_mode("iq") && is_iq_mode("iq384") && !is_iq_mode("iqx") && !is_iq_mode("usb"));
        assert_eq!(
            StreamOptions::default(),
            StreamOptions {
                opus: false,
                iq_margin_db: 15
            }
        );
    }

    #[test]
    fn tune_messages() {
        assert_eq!(
            v(&tune_message(&usb())),
            json!({"type": "tune", "frequency": 14074000, "mode": "usb", "bandwidthLow": 50, "bandwidthHigh": 2700})
        );
        for mode in ["iq", "iq48", "iq384"] {
            assert_eq!(
                v(&tune_message(&Tuning {
                    mode: mode.into(),
                    ..usb()
                })),
                json!({"type": "tune", "frequency": 14074000, "mode": mode})
            );
        }
    }

    #[test]
    fn agc_messages() {
        let a = Agc {
            enable: true,
            hang_time: 1.1,
            recovery_rate: 20.0,
            threshold: -15.0,
        };
        assert_eq!(
            agc_message(&a),
            r#"{"agcEnable":true,"agcHangTime":1.1,"agcRecoveryRate":20.0,"agcThreshold":-15.0,"type":"set_agc"}"#
        );
        let wild = Agc {
            enable: false,
            hang_time: 12.0,
            recovery_rate: 0.5,
            threshold: -60.0,
        };
        assert_eq!(
            v(&agc_message(&wild)),
            json!({"type": "set_agc", "agcEnable": false, "agcHangTime": 10.0, "agcRecoveryRate": 1.0, "agcThreshold": -30.0})
        );
        let neg = Agc {
            enable: true,
            hang_time: -1.0,
            recovery_rate: 200.0,
            threshold: 3.0,
        };
        assert_eq!(
            v(&agc_message(&neg)),
            json!({"type": "set_agc", "agcEnable": true, "agcHangTime": 0.0, "agcRecoveryRate": 100.0, "agcThreshold": 0.0})
        );
    }

    #[test]
    fn squelch_messages() {
        assert_eq!(
            v(&squelch_message(-999.0, 0.0)),
            json!({"type": "set_squelch", "squelchOpen": -999})
        );
        assert_eq!(
            v(&squelch_message(-1500.0, 0.0)),
            json!({"type": "set_squelch", "squelchOpen": -999})
        );
        assert_eq!(
            v(&squelch_message(f32::NAN, 0.0)),
            json!({"type": "set_squelch", "squelchOpen": -999})
        );
        assert_eq!(
            v(&squelch_message(10.0, 7.5)),
            json!({"type": "set_squelch", "squelchOpen": 10.0, "squelchClose": 7.5})
        );
        assert_eq!(
            v(&squelch_message(6.3, 6.3)),
            json!({"type": "set_squelch", "squelchOpen": 6.3, "squelchClose": 4.3})
        );
        assert_eq!(
            v(&squelch_message(80.0, 60.0)),
            json!({"type": "set_squelch", "squelchOpen": 50.0, "squelchClose": 48.0})
        );
        assert_eq!(
            v(&squelch_message(-49.0, -70.0)),
            json!({"type": "set_squelch", "squelchOpen": -49.0, "squelchClose": -50.0})
        );
        assert_eq!(
            v(&squelch_message(-50.0, -50.0)),
            json!({"type": "set_squelch", "squelchOpen": -48.0, "squelchClose": -50.0})
        );
    }

    #[test]
    fn server_messages() {
        match server_message(r#"{"type":"error","error":"Rate limit exceeded. Please slow down.","status":429}"#) {
            Err(Error::Refused { status: 429, reason }) => assert_eq!(reason, "Rate limit exceeded. Please slow down."),
            e => panic!("{e:?}"),
        }
        match server_message(r#"{"type":"error","error":"Invalid session. Please refresh the page and try again."}"#) {
            Err(Error::Refused { status: 0, reason }) => assert!(reason.starts_with("Invalid session")),
            e => panic!("{e:?}"),
        }
        assert!(matches!(
            server_message(r#"{"type":"pong","serverTimeNs":1765965600123456789}"#),
            Ok(Event::Pong)
        ));
        match server_message(
            r#"{"type":"status","sessionId":"x","frequency":7074000,"mode":"usb","sampleRate":12000,"channels":1}"#,
        ) {
            Ok(Event::Status(s)) => assert_eq!(s["frequency"], 7074000),
            e => panic!("{e:?}"),
        }
        assert!(matches!(
            server_message(r#"{"type":"squelch_updated","info":{"mode":"always_open"}}"#),
            Ok(Event::Other(_))
        ));
        assert!(matches!(server_message("oops"), Err(Error::Protocol(_))));
    }

    #[test]
    fn socket_errors() {
        let io = |k| tungstenite::Error::Io(io::Error::from(k));
        assert!(matches!(read_error::<Event>(io(ErrorKind::WouldBlock)), Ok(None)));
        assert!(matches!(read_error::<Event>(io(ErrorKind::TimedOut)), Ok(None)));
        assert!(matches!(read_error::<Event>(io(ErrorKind::UnexpectedEof)), Err(Error::Closed(r)) if r.is_empty()));
        assert!(matches!(read_error::<Event>(io(ErrorKind::ConnectionReset)), Err(Error::Closed(r)) if !r.is_empty()));
        assert!(matches!(
            read_error::<Event>(tungstenite::Error::ConnectionClosed),
            Err(Error::Closed(_))
        ));
        assert!(matches!(
            read_error::<Event>(tungstenite::Error::Protocol(
                tungstenite::error::ProtocolError::ResetWithoutClosingHandshake
            )),
            Err(Error::Closed(_))
        ));
        assert!(matches!(
            read_error::<Event>(tungstenite::Error::Utf8("x".into())),
            Err(Error::Protocol(_))
        ));
    }

    #[test]
    fn escaping() {
        assert_eq!(escape("aZ09-._~"), "aZ09-._~");
        assert_eq!(escape("a b&c=d/é"), "a%20b%26c%3Dd%2F%C3%A9");
    }

    #[test]
    fn tls_config_builds() {
        let c = tls_config();
        assert!(Arc::ptr_eq(&c, &tls_config()));
    }
}
