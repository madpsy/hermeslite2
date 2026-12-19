//! Amplifiers on the network, behind the serial port's interface so the link (its thread, polling, band following,
//! commands, tests of a port) is the same: a TCP connection (a KPA1500's LAN port: the same text as on its USB), or
//! HTTP requests (an RF-KIT's REST API: each request on a connection of its own, one at a time, its response handed back
//! as one with a length, or as a 599 with the reason when there was none).

use parking_lot::{Condvar, Mutex};
use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Connecting gives up after this.
const CONNECT: Duration = Duration::from_secs(4);
/// An HTTP request: no byte for this long, or this long in all, and it's given up (a peer that trickles can't hold
/// the one slot).
const IDLE: Duration = Duration::from_secs(4);
const WHOLE: Duration = Duration::from_secs(10);
/// No response is longer (none of an RF-KIT's is more than a few hundred bytes).
pub const MAX_BODY: usize = 64 * 1024;
/// The status a request that got no response is handed back with.
pub const NO_RESPONSE: u16 = 599;

/// A serial device's name, not an address: `/dev/...`, `COM3`, `\\.\COM10`.
pub fn looks_serial(s: &str) -> bool {
    let s = s.trim();
    let com = s.len() > 3 && s[..3].eq_ignore_ascii_case("com") && s[3..].bytes().all(|b| b.is_ascii_digit());
    s.starts_with('/') || s.starts_with("\\\\") || com
}

/// "host", "host:port", "[v6]:port", "v6", with or without "tcp://" or "http://" and a trailing "/": the host and port.
pub fn parse_addr(s: &str, default_port: u16) -> Result<(String, u16), String> {
    let mut a = s.trim();
    for scheme in ["tcp://", "http://"] {
        if a.len() >= scheme.len() && a[..scheme.len()].eq_ignore_ascii_case(scheme) {
            a = &a[scheme.len()..];
        }
    }
    let a = a.trim_end_matches('/');
    if a.is_empty() || a.contains(['/', '@', ' ', '?', '#']) {
        return Err(format!(
            "\"{}\" isn't an address (a host name or IP address, and :port if not {default_port})",
            s.trim()
        ));
    }
    let port = |p: &str| p.parse::<u16>().ok().filter(|&p| p > 0).ok_or_else(|| format!("\"{p}\" isn't a port"));
    if let Some(rest) = a.strip_prefix('[') {
        let (host, after) = rest.split_once(']').ok_or_else(|| format!("\"{a}\": no closing ]"))?;
        return Ok((
            host.to_string(),
            if after.is_empty() {
                default_port
            } else {
                port(after.strip_prefix(':').ok_or_else(|| format!("\"{a}\": : and the port after ]"))?)?
            },
        ));
    }
    match a.matches(':').count() {
        0 => Ok((a.to_string(), default_port)),
        1 => {
            let (h, p) = a.split_once(':').unwrap_or((a, ""));
            if h.is_empty() {
                return Err(format!("\"{a}\": no host"));
            }
            Ok((h.to_string(), port(p)?))
        }
        // (a bare IPv6 address)
        _ => Ok((a.to_string(), default_port)),
    }
}

/// The address as the Host header gives it.
fn host_header(host: &str, port: u16) -> String {
    if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
}

fn resolve(host: &str, port: u16) -> Result<SocketAddr, String> {
    (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("{host}: {e}"))?
        .next()
        .ok_or_else(|| format!("{host}: no address"))
}

fn connect(addr: SocketAddr, what: &str) -> Result<TcpStream, String> {
    let s = TcpStream::connect_timeout(&addr, CONNECT).map_err(|e| match e.kind() {
        ErrorKind::ConnectionRefused => {
            format!("{what}: connection refused (another program connected to it, or not its port?)")
        }
        ErrorKind::TimedOut | ErrorKind::WouldBlock => {
            format!("{what}: no answer from the address (is it on, on this network?)")
        }
        _ => format!("{what}: {e}"),
    })?;
    let _ = s.set_nodelay(true);
    Ok(s)
}

/// A KPA1500 on its LAN port: one TCP connection, the same bytes as its USB.
pub fn tcp(port: &str, default_port: u16) -> Result<super::Port, String> {
    let (host, p) = parse_addr(port, default_port)?;
    let s = connect(resolve(&host, p)?, port)?;
    Ok(Box::new(NetPort { name: port.to_string(), s, timeout: Duration::from_millis(20) }))
}

/// An RF-KIT's REST API: checked that something listens there now (a wrong address says so at once), then a request
/// per connection.
pub fn http(port: &str, default_port: u16) -> Result<super::Port, String> {
    let (host, p) = parse_addr(port, default_port)?;
    let addr = resolve(&host, p)?;
    drop(connect(addr, port)?);
    Ok(Box::new(HttpPort::new(port, addr, host_header(&host, p))))
}

fn not_serial() -> serialport::Error {
    serialport::Error::new(serialport::ErrorKind::Unknown, "not a serial port")
}

/// What a network link answers for the serial port's settings: nothing to set, no lines.
macro_rules! no_serial_settings {
    () => {
        fn baud_rate(&self) -> serialport::Result<u32> {
            Ok(0)
        }
        fn data_bits(&self) -> serialport::Result<serialport::DataBits> {
            Ok(serialport::DataBits::Eight)
        }
        fn flow_control(&self) -> serialport::Result<serialport::FlowControl> {
            Ok(serialport::FlowControl::None)
        }
        fn parity(&self) -> serialport::Result<serialport::Parity> {
            Ok(serialport::Parity::None)
        }
        fn stop_bits(&self) -> serialport::Result<serialport::StopBits> {
            Ok(serialport::StopBits::One)
        }
        fn timeout(&self) -> Duration {
            self.timeout
        }
        fn set_baud_rate(&mut self, _: u32) -> serialport::Result<()> {
            Ok(())
        }
        fn set_data_bits(&mut self, _: serialport::DataBits) -> serialport::Result<()> {
            Ok(())
        }
        fn set_flow_control(&mut self, _: serialport::FlowControl) -> serialport::Result<()> {
            Ok(())
        }
        fn set_parity(&mut self, _: serialport::Parity) -> serialport::Result<()> {
            Ok(())
        }
        fn set_stop_bits(&mut self, _: serialport::StopBits) -> serialport::Result<()> {
            Ok(())
        }
        fn set_timeout(&mut self, t: Duration) -> serialport::Result<()> {
            self.timeout = t;
            Ok(())
        }
        fn write_request_to_send(&mut self, _: bool) -> serialport::Result<()> {
            Ok(())
        }
        fn write_data_terminal_ready(&mut self, _: bool) -> serialport::Result<()> {
            Ok(())
        }
        fn read_clear_to_send(&mut self) -> serialport::Result<bool> {
            Ok(false)
        }
        fn read_data_set_ready(&mut self) -> serialport::Result<bool> {
            Ok(false)
        }
        fn read_ring_indicator(&mut self) -> serialport::Result<bool> {
            Ok(false)
        }
        fn read_carrier_detect(&mut self) -> serialport::Result<bool> {
            Ok(false)
        }
        fn bytes_to_write(&self) -> serialport::Result<u32> {
            Ok(0)
        }
        fn try_clone(&self) -> serialport::Result<Box<dyn serialport::SerialPort>> {
            Err(not_serial())
        }
        fn set_break(&self) -> serialport::Result<()> {
            Ok(())
        }
        fn clear_break(&self) -> serialport::Result<()> {
            Ok(())
        }
    };
}

/// A TCP connection as a serial port.
struct NetPort {
    name: String,
    s: TcpStream,
    timeout: Duration,
}

impl Read for NetPort {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        self.s.set_read_timeout(Some(self.timeout.max(Duration::from_millis(1))))?;
        match self.s.read(out) {
            // (closed by the amplifier: an error, so the link opens it again)
            Ok(0) if !out.is_empty() => {
                Err(std::io::Error::new(ErrorKind::UnexpectedEof, "the amplifier closed the connection"))
            }
            r => r,
        }
    }
}

impl Write for NetPort {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.s.write(b)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.s.flush()
    }
}

impl serialport::SerialPort for NetPort {
    fn name(&self) -> Option<String> {
        Some(self.name.clone())
    }
    no_serial_settings!();
    fn bytes_to_read(&self) -> serialport::Result<u32> {
        Ok(0)
    }
    fn clear(&self, which: serialport::ClearBuffer) -> serialport::Result<()> {
        // (what's waiting is read and dropped)
        if matches!(which, serialport::ClearBuffer::Input | serialport::ClearBuffer::All) {
            let _ = self.s.set_nonblocking(true);
            let mut buf = [0u8; 512];
            while matches!((&self.s).read(&mut buf), Ok(n) if n > 0) {}
            let _ = self.s.set_nonblocking(false);
        }
        Ok(())
    }
}

/// Responses waiting to be read, waited on.
#[derive(Default)]
struct Inbox {
    buf: Mutex<VecDeque<u8>>,
    cv: Condvar,
}

/// HTTP requests as a serial port: what's written is gathered until a whole request is in (its head and the body its
/// Content-Length gives), which goes, with its Host and "Connection: close" added, on a connection of its own from a
/// thread of its own, one at a time in order; each response comes back to be read, its body whole and its length given,
/// or as a 599 with the reason. A response for every request, in order: the driver matches them up.
struct HttpPort {
    name: String,
    out: Vec<u8>,
    reqs: Option<crossbeam_channel::Sender<Vec<u8>>>,
    inbox: Arc<Inbox>,
    timeout: Duration,
}

impl HttpPort {
    fn new(name: &str, addr: SocketAddr, host: String) -> HttpPort {
        let (tx, rx) = crossbeam_channel::unbounded::<Vec<u8>>();
        let inbox = Arc::new(Inbox::default());
        let ib = inbox.clone();
        let what = name.to_string();
        let _ = std::thread::Builder::new().name("amp-http".into()).spawn(move || {
            for req in rx {
                let resp = match request(addr, &host, &req) {
                    Ok((code, body)) => response(code, &body),
                    Err(e) => {
                        tracing::debug!("amplifier at {what}: {e}");
                        response(NO_RESPONSE, e.as_bytes())
                    }
                };
                ib.buf.lock().extend(resp);
                ib.cv.notify_all();
            }
        });
        HttpPort { name: name.to_string(), out: Vec::new(), reqs: Some(tx), inbox, timeout: Duration::from_millis(20) }
    }
}

impl Drop for HttpPort {
    fn drop(&mut self) {
        // (the thread ends once its last request is done)
        self.reqs.take();
    }
}

/// A response with its body's length.
pub fn response(code: u16, body: &[u8]) -> Vec<u8> {
    let mut r = format!(
        "HTTP/1.1 {code} {}\r\nContent-Length: {}\r\n\r\n",
        if code == NO_RESPONSE { "No response" } else { "-" },
        body.len()
    )
    .into_bytes();
    r.extend_from_slice(body);
    r
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

/// A header's value in a head (case ignored).
pub fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.split("\r\n").skip(1).find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

/// A whole message at the start of `b` (a request or a response with a Content-Length, none being 0): its head, its
/// body, and its length in all. None: not all in yet.
pub fn message(b: &[u8]) -> Option<(String, Vec<u8>, usize)> {
    let end = find(b, b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&b[..end]).into_owned();
    let len = header(&head, "content-length").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
    let total = end + 4 + len;
    (b.len() >= total).then(|| (head, b[end + 4..total].to_vec(), total))
}

/// One request on a connection of its own: the status and the body (de-chunked).
fn request(addr: SocketAddr, host: &str, req: &[u8]) -> Result<(u16, Vec<u8>), String> {
    let line_end = find(req, b"\r\n").ok_or("a request without its line")?;
    let mut r = req[..line_end + 2].to_vec();
    r.extend_from_slice(format!("Host: {host}\r\nConnection: close\r\n").as_bytes());
    r.extend_from_slice(&req[line_end + 2..]);
    let mut s = connect(addr, host)?;
    s.set_write_timeout(Some(IDLE)).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(IDLE)).map_err(|e| e.to_string())?;
    s.write_all(&r).map_err(|e| format!("{host}: {e}"))?;
    let t0 = Instant::now();
    let mut got = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        if t0.elapsed() >= WHOLE {
            return Err(format!("{host}: no whole response in {} s", WHOLE.as_secs()));
        }
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => got.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                return Err(format!("{host}: no answer for {} s", IDLE.as_secs()));
            }
            Err(e) => return Err(format!("{host}: {e}")),
        }
        if got.len() > MAX_BODY + 8192 {
            return Err(format!("{host}: too long a response (not an amplifier's)"));
        }
        // (a length given and all in: done, whether or not it closes)
        if let Some(end) = find(&got, b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&got[..end]);
            let chunked = header(&head, "transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked"));
            if !chunked
                && let Some(len) = header(&head, "content-length").and_then(|v| v.parse::<usize>().ok())
                && got.len() >= end + 4 + len
            {
                got.truncate(end + 4 + len);
                break;
            }
        }
    }
    parse_response(&got).map_err(|e| format!("{host}: {e}"))
}

/// A response as it came: the status and the body (by its length, chunked, or to the end).
pub fn parse_response(got: &[u8]) -> Result<(u16, Vec<u8>), String> {
    let end = find(got, b"\r\n\r\n").ok_or("not an HTTP response")?;
    let head = String::from_utf8_lossy(&got[..end]);
    let mut first = head.split("\r\n").next().unwrap_or("").split(' ');
    let proto = first.next().unwrap_or("");
    let code = first
        .next()
        .and_then(|c| c.parse::<u16>().ok())
        .filter(|_| proto.starts_with("HTTP/"))
        .ok_or("not an HTTP response")?;
    let rest = &got[end + 4..];
    let body = if header(&head, "transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked")) {
        dechunk(rest)?
    } else if let Some(len) = header(&head, "content-length").and_then(|v| v.parse::<usize>().ok()) {
        rest.get(..len).ok_or("the response ended early")?.to_vec()
    } else {
        rest.to_vec()
    };
    if body.len() > MAX_BODY {
        return Err("too long a response (not an amplifier's)".into());
    }
    Ok((code, body))
}

fn dechunk(mut b: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let e = find(b, b"\r\n").ok_or("a chunk without its size")?;
        let size_s = String::from_utf8_lossy(&b[..e]);
        let size = usize::from_str_radix(size_s.split(';').next().unwrap_or("").trim(), 16)
            .map_err(|_| "a chunk's size isn't a number")?;
        b = &b[e + 2..];
        if size == 0 {
            return Ok(out);
        }
        out.extend_from_slice(b.get(..size).ok_or("the response ended early")?);
        b = b.get(size + 2..).ok_or("the response ended early")?;
        if out.len() > MAX_BODY {
            return Err("too long a response (not an amplifier's)".into());
        }
    }
}

impl Read for HttpPort {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let mut q = self.inbox.buf.lock();
        if q.is_empty() {
            self.inbox.cv.wait_for(&mut q, self.timeout);
        }
        let n = q.len().min(out.len());
        if n == 0 {
            return Err(std::io::Error::new(ErrorKind::TimedOut, "timed out"));
        }
        for (o, b) in out.iter_mut().zip(q.drain(..n)) {
            *o = b;
        }
        Ok(n)
    }
}

impl Write for HttpPort {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.out.extend_from_slice(b);
        while let Some((_, _, total)) = message(&self.out) {
            let req: Vec<u8> = self.out.drain(..total).collect();
            if let Some(tx) = &self.reqs {
                let _ = tx.send(req);
            }
        }
        if self.out.len() > MAX_BODY {
            self.out.clear();
            return Err(std::io::Error::other("too long a request"));
        }
        Ok(b.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl serialport::SerialPort for HttpPort {
    fn name(&self) -> Option<String> {
        Some(self.name.clone())
    }
    no_serial_settings!();
    fn bytes_to_read(&self) -> serialport::Result<u32> {
        Ok(self.inbox.buf.lock().len() as u32)
    }
    fn clear(&self, which: serialport::ClearBuffer) -> serialport::Result<()> {
        if matches!(which, serialport::ClearBuffer::Input | serialport::ClearBuffer::All) {
            self.inbox.buf.lock().clear();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn addresses_and_serial_names() {
        assert_eq!(parse_addr("192.168.1.50", 1500), Ok(("192.168.1.50".into(), 1500)));
        assert_eq!(parse_addr(" kpa1500.local:1501 ", 1500), Ok(("kpa1500.local".into(), 1501)));
        assert_eq!(parse_addr("http://rf2k:8081/", 8080), Ok(("rf2k".into(), 8081)));
        assert_eq!(parse_addr("TCP://10.0.0.2", 1500), Ok(("10.0.0.2".into(), 1500)));
        assert_eq!(parse_addr("[fe80::1]:9000", 1500), Ok(("fe80::1".into(), 9000)));
        assert_eq!(parse_addr("[::1]", 1500), Ok(("::1".into(), 1500)));
        assert_eq!(parse_addr("fe80::1", 1500), Ok(("fe80::1".into(), 1500)));
        for bad in ["", "host:0", "host:x", ":80", "a/b", "user@host", "[::1", "a b"] {
            assert!(parse_addr(bad, 1500).is_err(), "{bad}");
        }
        assert_eq!(host_header("::1", 80), "[::1]:80");
        for s in ["/dev/ttyUSB0", "COM3", "com12", "\\\\.\\COM10", "/dev/cu.usbserial-A1"] {
            assert!(looks_serial(s), "{s}");
        }
        for s in ["192.168.1.50", "kpa1500.local:1500", "COMPUTER", "com"] {
            assert!(!looks_serial(s), "{s}");
        }
        use super::super::Transport;
        assert!(Transport::SerialOrTcp(1500).is_net("10.0.0.2") && !Transport::SerialOrTcp(1500).is_net("COM4"));
        assert!(Transport::Http(8080).is_net("/dev/x") && !Transport::Serial.is_net("10.0.0.2"));
    }

    #[test]
    fn responses_are_read_by_length_chunked_or_to_the_end() {
        assert_eq!(
            parse_response(b"HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{\"a\":1}"),
            Ok((200, b"{\"a\":1}".to_vec()))
        );
        assert_eq!(
            parse_response(b"HTTP/1.1 409 Conflict\r\ncontent-length: 2\r\n\r\nabXX"),
            Ok((409, b"ab".to_vec()))
        );
        assert_eq!(
            parse_response(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;x=1\r\nde\r\n0\r\n\r\n"
            ),
            Ok((200, b"abcde".to_vec()))
        );
        assert!(parse_response(b"SSH-2.0-OpenSSH\r\n\r\n").is_err());
        assert!(parse_response(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nab").is_err());
        let (head, body, n) = message(b"PUT /x HTTP/1.1\r\nContent-Length: 3\r\n\r\nabcGET").unwrap();
        assert_eq!((head.as_str(), body.as_slice(), n), ("PUT /x HTTP/1.1\r\nContent-Length: 3", &b"abc"[..], 41));
        assert!(message(b"PUT /x HTTP/1.1\r\nContent-Length: 3\r\n\r\nab").is_none());
        assert_eq!(header("HTTP/1.1 200 OK\r\nX-A: b", "x-a"), Some("b"));
    }

    /// A server answering each connection's request with `answer`, handing back what it was sent.
    fn server(answer: &'static [u8]) -> (SocketAddr, std::sync::mpsc::Receiver<String>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for c in l.incoming() {
                let Ok(mut c) = c else { break };
                let mut got = Vec::new();
                let mut buf = [0u8; 1024];
                c.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
                while message(&got).is_none() {
                    match c.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => got.extend_from_slice(&buf[..n]),
                    }
                }
                if got.is_empty() {
                    continue;
                }
                let _ = tx.send(String::from_utf8_lossy(&got).into_owned());
                let _ = c.write_all(answer);
            }
        });
        (addr, rx)
    }

    fn read_all(p: &mut dyn serialport::SerialPort, want: usize) -> Vec<u8> {
        let t0 = Instant::now();
        let mut got = Vec::new();
        let mut buf = [0u8; 256];
        while got.len() < want && t0.elapsed() < Duration::from_secs(5) {
            if let Ok(n) = p.read(&mut buf) {
                got.extend_from_slice(&buf[..n]);
            }
        }
        got
    }

    #[test]
    fn http_requests_go_one_per_connection_and_come_back_with_their_length() {
        let (addr, sent) =
            server(b"HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{\"operate_mode\":\"STANDBY\"}");
        let mut p = http(&addr.to_string(), 8080).unwrap();
        // two requests, written in pieces
        p.write_all(b"GET /operate-mode HTTP/1.1\r\n\r\nPUT /operate-mode HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: 26\r\n").unwrap();
        p.write_all(b"\r\n{\"operate_mode\":\"OPERATE\"}").unwrap();
        let one = response(200, b"{\"operate_mode\":\"STANDBY\"}");
        assert_eq!(read_all(&mut *p, one.len() * 2), [one.clone(), one].concat());
        // (the connect check at open is a connection without a request: the server skips it)
        let a = sent.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(
            a.starts_with("GET /operate-mode HTTP/1.1\r\nHost: 127.0.0.1:") && a.contains("Connection: close\r\n"),
            "{a}"
        );
        let b = sent.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(
            b.starts_with("PUT /operate-mode HTTP/1.1\r\nHost: ")
                && b.ends_with("\r\n\r\n{\"operate_mode\":\"OPERATE\"}"),
            "{b}"
        );
    }

    #[test]
    fn an_http_amplifier_that_goes_away_answers_599() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let mut p = http(&addr.to_string(), 8080).unwrap();
        drop(l);
        p.write_all(b"GET /power HTTP/1.1\r\n\r\n").unwrap();
        let got = read_all(&mut *p, 20);
        let (head, body, _) = message(&got).expect("a whole response");
        assert!(head.starts_with("HTTP/1.1 599 "), "{head}");
        assert!(String::from_utf8_lossy(&body).contains("refused"), "{}", String::from_utf8_lossy(&body));
        // nothing listening at all: said at open
        assert!(http(&addr.to_string(), 8080).err().unwrap().contains("refused"));
    }

    #[test]
    fn a_tcp_link_reads_writes_and_says_when_it_closes() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let mut p = tcp(&addr.to_string(), 1500).unwrap();
        let (mut c, _) = l.accept().unwrap();
        p.write_all(b"^RV;").unwrap();
        let mut buf = [0u8; 16];
        let n = c.read(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"^RV;");
        let mut empty = [0u8; 16];
        assert!(
            matches!(p.read(&mut empty).unwrap_err().kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut),
            "nothing yet: as a serial port's timeout"
        );
        c.write_all(b"^RV03.02;").unwrap();
        assert_eq!(read_all(&mut *p, 9), b"^RV03.02;");
        drop(c);
        let t0 = Instant::now();
        let e = loop {
            match p.read(&mut empty) {
                Err(e) if e.kind() == ErrorKind::UnexpectedEof => break e,
                _ if t0.elapsed() > Duration::from_secs(2) => panic!("not told it closed"),
                _ => {}
            }
        };
        assert!(e.to_string().contains("closed"));
    }
}
