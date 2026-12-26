//! The way to the server: http or https, its pages' API and its WebSockets, with the password.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, RootCertStore, SignatureScheme, StreamOwned};
use tungstenite::client::IntoClientRequest;
use tungstenite::http::HeaderValue;
use tungstenite::{Message, WebSocket};

/// Why the server can't be used: for good (what's asked of it is wrong), or for now.
#[derive(Debug, PartialEq)]
pub enum Bad {
    Stop(String),
    Again(String),
}

const CONNECT: Duration = Duration::from_secs(8);
const ANSWER: Duration = Duration::from_secs(15);
const GOODBYE: Duration = Duration::from_secs(2);
/// An answer of its API's: no longer than this, in bytes and in all.
const ANSWER_MAX: usize = 4 << 20;
const ANSWER_ALL: Duration = Duration::from_secs(30);

pub trait Stream: Read + Write + Send {}
impl<T: Read + Write + Send> Stream for T {}

pub struct Server {
    pub host: String,
    port: u16,
    tls: Option<Arc<ClientConfig>>,
    password: Option<String>,
}

/// A server as it may be written: (https, host, port).
fn address(s: &str) -> Result<(bool, String, u16), String> {
    let bad = || format!("“{s}” isn't a server: a name or address, or its page's URL");
    let (scheme, rest) = s.split_once("://").map_or((None, s), |(a, b)| (Some(a.to_ascii_lowercase()), b));
    let at = rest.split(['/', '?', '#']).next().unwrap_or("");
    let (host, port) = if let Some(v6) = at.strip_prefix('[') {
        let (h, p) = v6.split_once(']').ok_or_else(bad)?;
        (h, p.strip_prefix(':'))
    } else if at.matches(':').count() > 1 {
        (at, None)
    } else {
        at.split_once(':').map_or((at, None), |(h, p)| (h, Some(p)))
    };
    if host.is_empty() || host.contains(['@', ' ']) {
        return Err(bad());
    }
    let tls = match scheme.as_deref() {
        Some("http" | "ws") => false,
        Some("https" | "wss") => true,
        None => !loopback(host),
        Some(_) => return Err(bad()),
    };
    let port = match port {
        Some(p) => p.parse().map_err(|_| bad())?,
        None if tls => 443,
        // (this computer's, with no port said: the one hl2trx has)
        None if scheme.is_none() => 8073,
        None => 80,
    };
    Ok((tls, host.to_string(), port))
}

pub fn loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|a| a.is_loopback())
}

impl Server {
    pub fn new(url: &str, password: Option<String>, ca: Option<&str>, insecure: bool) -> Result<Server, String> {
        let (tls, host, port) = address(url)?;
        if password.as_ref().is_some_and(|p| HeaderValue::from_str(&format!("Bearer {p}")).is_err()) {
            return Err("the password has characters that can't be sent".into());
        }
        Ok(Server { tls: if tls { Some(tls_config(ca, insecure)?) } else { None }, host, port, password })
    }

    /// Whether the password goes over the network where others could read it.
    pub fn in_the_clear(&self) -> bool {
        self.tls.is_none() && self.password.is_some() && !loopback(&self.host)
    }

    fn authority(&self) -> String {
        let host = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        if self.port == if self.tls.is_some() { 443 } else { 80 } { host } else { format!("{host}:{}", self.port) }
    }

    fn open(&self) -> Result<(Box<dyn Stream>, TcpStream), Bad> {
        let again = |e: std::io::Error| Bad::Again(format!("{}: {e}", self.authority()));
        let mut last = None;
        let addrs = (self.host.as_str(), self.port).to_socket_addrs().map_err(again)?;
        let tcp =
            addrs.into_iter().find_map(|a| TcpStream::connect_timeout(&a, CONNECT).map_err(|e| last = Some(e)).ok());
        let Some(mut tcp) = tcp else {
            return Err(again(last.unwrap_or_else(|| std::io::Error::other("no address"))));
        };
        let _ = tcp.set_nodelay(true);
        tcp.set_read_timeout(Some(ANSWER)).and_then(|_| tcp.set_write_timeout(Some(ANSWER))).map_err(again)?;
        let control = tcp.try_clone().map_err(again)?;
        let Some(tls) = &self.tls else { return Ok((Box::new(tcp), control)) };
        let name = ServerName::try_from(self.host.clone()).map_err(|e| Bad::Stop(format!("{}: {e}", self.host)))?;
        let mut c = ClientConnection::new(tls.clone(), name).map_err(|e| Bad::Stop(e.to_string()))?;
        while c.is_handshaking() {
            c.complete_io(&mut tcp).map_err(|e| {
                use rustls::CertificateError as X;
                match e.get_ref().and_then(|e| e.downcast_ref()) {
                    // (a computer whose clock isn't set yet, as a Raspberry Pi's at its start)
                    Some(rustls::Error::InvalidCertificate(
                        X::NotValidYet | X::NotValidYetContext { .. } | X::Expired | X::ExpiredContext { .. },
                    )) => Bad::Again(format!("{}: {e}. Is this computer's clock right?", self.authority())),
                    Some(rustls::Error::InvalidCertificate(_)) => Bad::Stop(format!(
                        "{0}: {e}. If it's the server's own certificate, fetch its authority's from https://{0}/ca.crt and give it with --ca",
                        self.authority()
                    )),
                    _ => again(e),
                }
            })?;
        }
        Ok((Box::new(StreamOwned::new(c, tcp)), control))
    }

    /// Where a browser finds it.
    pub fn page(&self) -> String {
        format!("{}://{}/", if self.tls.is_some() { "https" } else { "http" }, self.authority())
    }

    /// One of its pages' answers.
    pub fn get(&self, path: &str) -> Result<serde_json::Value, Bad> {
        let (mut s, _) = self.open()?;
        let auth = self.password.as_ref().map_or(String::new(), |p| format!("Authorization: Bearer {p}\r\n"));
        // (1.0: the answer whole, then the end)
        let ask =
            format!("GET {path} HTTP/1.0\r\nHost: {}\r\nAccept: application/json\r\n{auth}\r\n", self.authority());
        let (mut b, mut part, till) = (Vec::new(), [0u8; 16_384], Instant::now() + ANSWER_ALL);
        let mut r = s.write_all(ask.as_bytes()).and_then(|_| s.flush());
        while r.is_ok() {
            match s.read(&mut part) {
                Ok(0) => break,
                Ok(n) => b.extend_from_slice(&part[..n]),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => r = Err(e),
            }
            if b.len() > ANSWER_MAX || Instant::now() > till || crate::stopping() {
                return Err(self.said(0, path));
            }
        }
        // (an end without TLS's own goodbye will do, if the answer's all there)
        match answer(&b) {
            Ok(v) => Ok(v),
            Err(_) if r.is_err() => Err(Bad::Again(format!("{}: {}", self.authority(), r.unwrap_err()))),
            Err(e) => Err(self.said(e, path)),
        }
    }

    /// An HTTP status that isn't what was asked for.
    fn said(&self, status: u16, path: &str) -> Bad {
        match status {
            401 | 403 if self.password.is_some() => {
                Bad::Stop(format!("{} doesn't take the password", self.authority()))
            }
            401 | 403 => Bad::Stop(format!("{} wants its password (--password-file)", self.authority())),
            300..=399 => Bad::Stop(format!("{} sends us elsewhere: give its https:// address", self.authority())),
            0 => Bad::Again(format!("{} isn't answering as hl2trx does", self.authority())),
            n => Bad::Again(format!("{} answers {path} with HTTP {n}", self.authority())),
        }
    }

    pub fn socket(&self, path: &str, protocol: &str) -> Result<Socket, Bad> {
        let (s, control) = self.open()?;
        let scheme = if self.tls.is_some() { "wss" } else { "ws" };
        let mut q = format!("{scheme}://{}{path}", self.authority())
            .into_client_request()
            .map_err(|e| Bad::Stop(format!("{}: {e}", self.authority())))?;
        let h = q.headers_mut();
        h.insert("Sec-WebSocket-Protocol", HeaderValue::from_str(protocol).unwrap());
        let agent = HeaderValue::from_str(&format!("hl2trx-packet/{}", crate::args::VERSION));
        h.insert("User-Agent", agent.unwrap());
        if let Some(p) = &self.password {
            h.insert("Authorization", HeaderValue::from_str(&format!("Bearer {p}")).unwrap());
        }
        match tungstenite::client(q, s) {
            Ok((ws, _)) => Ok(Socket { ws, control }),
            Err(tungstenite::HandshakeError::Failure(tungstenite::Error::Http(r))) => {
                Err(self.said(r.status().as_u16(), path))
            }
            Err(e) => Err(Bad::Again(format!("{}{path}: {e}", self.authority()))),
        }
    }
}

/// An HTTP answer's JSON; its status if it isn't a good one (0: it isn't HTTP, or JSON).
fn answer(b: &[u8]) -> Result<serde_json::Value, u16> {
    let end = b.windows(4).position(|w| w == b"\r\n\r\n").ok_or(0u16)?;
    let head = std::str::from_utf8(&b[..end]).map_err(|_| 0u16)?;
    let status = head.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    if status != 200 {
        return Err(status);
    }
    serde_json::from_slice(&b[end + 4..]).map_err(|_| 0)
}

pub struct Socket {
    ws: WebSocket<Box<dyn Stream>>,
    control: TcpStream,
}

impl Socket {
    /// The next message, waited for this long at most: None, there's none yet.
    pub fn read(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, String> {
        let _ = self.control.set_read_timeout(Some(wait));
        match self.ws.read() {
            Ok(Message::Binary(b)) => Ok(Some(b.to_vec())),
            Ok(Message::Close(_)) => Err("the server closed the connection".into()),
            Ok(_) => Ok(None),
            // (interrupted: we were told to stop, most likely)
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) =>
            {
                Ok(None)
            }
            Err(e) => Err(format!("the connection to the server went: {e}")),
        }
    }

    /// The next message, if there's one already. (Not a read with a short wait: Windows makes that half a second.)
    pub fn poll(&mut self) -> Result<Option<Vec<u8>>, String> {
        let _ = self.control.set_nonblocking(true);
        let r = self.read(ANSWER);
        let _ = self.control.set_nonblocking(false);
        r
    }

    pub fn send(&mut self, m: wire::pb::client_message::Msg, req_id: u32) -> Result<(), String> {
        use wire::Message as _;
        let m = wire::pb::ClientMessage { req_id, msg: Some(m) };
        let mut b = vec![wire::TYPE_CONTROL, 2];
        m.encode(&mut b).expect("a Vec grows");
        self.ws.send(Message::binary(b)).map_err(|e| format!("the connection to the server went: {e}"))
    }

    /// Closed once the server has read all that was sent: closed with its audio still unread, that would be lost.
    pub fn close(&mut self) {
        let till = Instant::now() + GOODBYE;
        let _ = self.ws.close(None);
        while Instant::now() < till && self.read(Duration::from_millis(100)).is_ok() {}
    }
}

fn tls_config(ca: Option<&str>, insecure: bool) -> Result<Arc<ClientConfig>, String> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let b = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?;
    if insecure {
        return Ok(Arc::new(
            b.dangerous().with_custom_certificate_verifier(Arc::new(Any(provider))).with_no_client_auth(),
        ));
    }
    let mut roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    if let Some(path) = ca {
        let b = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
        // (PEM, or the DER the server gives phones)
        let pem: Vec<_> = CertificateDer::pem_slice_iter(&b).filter_map(Result::ok).collect();
        let certs = if pem.is_empty() { vec![CertificateDer::from(b)] } else { pem };
        for c in certs {
            roots.add(c).map_err(|e| format!("{path} isn't a certificate authority's: {e}"))?;
        }
    }
    Ok(Arc::new(b.with_root_certificates(roots).with_no_client_auth()))
}

/// Any certificate will do (--insecure).
#[derive(Debug)]
struct Any(Arc<rustls::crypto::CryptoProvider>);

impl ServerCertVerifier for Any {
    fn verify_server_cert(
        &self,
        _: &CertificateDer,
        _: &[CertificateDer],
        _: &ServerName,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_however_its_written() {
        for (s, want) in [
            ("hl2trx.local", (true, "hl2trx.local", 443)),
            ("https://192.168.1.5/", (true, "192.168.1.5", 443)),
            ("http://192.168.1.5:8080/x?y", (false, "192.168.1.5", 8080)),
            ("http://pi", (false, "pi", 80)),
            ("pi:8443", (true, "pi", 8443)),
            ("localhost", (false, "localhost", 8073)),
            ("127.0.0.1:80", (false, "127.0.0.1", 80)),
            ("[::1]:8073", (false, "::1", 8073)),
            ("https://[fe80::1]", (true, "fe80::1", 443)),
            ("fe80::1", (true, "fe80::1", 443)),
        ] {
            assert_eq!(address(s), Ok((want.0, want.1.to_string(), want.2)), "{s}");
        }
        for bad in ["", "https://", "ftp://x", "pi:port", "me@pi", "[::1"] {
            assert!(address(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_password_goes_in_the_clear_only_over_http_to_another_computer() {
        let s = |url: &str, p: bool| Server::new(url, p.then(|| "x".into()), None, false).unwrap().in_the_clear();
        assert!(s("http://pi", true));
        assert!(!s("http://pi", false) && !s("https://pi", true) && !s("http://127.0.0.1:8073", true));
        assert!(Server::new("pi", Some("a\nb".into()), None, false).is_err());
    }

    #[test]
    fn an_answer_of_the_servers() {
        assert_eq!(answer(b"HTTP/1.0 200 OK\r\nA: b\r\n\r\n{\"a\":1}").unwrap()["a"], 1);
        assert_eq!(answer(b"HTTP/1.1 403 Forbidden\r\n\r\nno"), Err(403));
        assert_eq!(answer(b"HTTP/1.1 200 OK\r\n\r\n{\"a\""), Err(0));
        assert_eq!(answer(b"SSH-2.0"), Err(0));
    }
}
