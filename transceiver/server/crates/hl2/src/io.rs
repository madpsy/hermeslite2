//! Sockets: discovery, the command channel (port 1025, one command in flight, reply awaited) and the stream
//! socket (receives the stream; sends run/stop and keepalives, so the radio sees one host address and port).

use crate::proto::{self, Found, Reply, PACKET_LEN, PORT_CMD, PORT_DATA};
use socket2::{Domain, Protocol, Socket, Type};
use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

fn udp(recv_buf: usize) -> io::Result<UdpSocket> {
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    // Ask for a large receive buffer and take what the OS allows.
    let mut size = recv_buf;
    while size >= 256 << 10 {
        if s.set_recv_buffer_size(size).is_ok() {
            break;
        }
        size /= 2;
    }
    s.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)).into())?;
    Ok(s.into())
}

/// Broadcast a discovery request and collect the replies for `wait`.
pub fn discover(broadcast: Ipv4Addr, wait: Duration) -> io::Result<Vec<Found>> {
    discover_many(&[broadcast], wait)
}

/// Discovery sent to several addresses (the limited broadcast, each interface's directed broadcast, and unicast to
/// known radios) from one socket; replies merged by MAC.
pub fn discover_many(targets: &[Ipv4Addr], wait: Duration) -> io::Result<Vec<Found>> {
    let s = udp(1 << 20)?;
    s.set_broadcast(true)?;
    for t in targets {
        if let Err(e) = s.send_to(&proto::discovery(), SocketAddrV4::new(*t, PORT_DATA)) {
            // One unreachable target (an interface going down) mustn't stop the scan.
            if targets.len() == 1 {
                return Err(e);
            }
        }
    }
    let end = Instant::now() + wait;
    let mut found: Vec<Found> = Vec::new();
    let mut buf = [0u8; 2048];
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        s.set_read_timeout(Some(left))?;
        match s.recv_from(&mut buf) {
            Ok((n, SocketAddr::V4(a))) => {
                if let Some(reply) = Reply::parse(&buf[..n])
                    && !found.iter().any(|f| f.reply.mac == reply.mac)
                {
                    found.push(Found { ip: *a.ip(), reply });
                }
            }
            Ok(_) => {}
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => break,
            Err(e) => return Err(e),
        }
    }
    Ok(found)
}

/// The command channel. Replies carry no command identity, so exactly one command is in flight.
pub struct Control {
    sock: UdpSocket,
    to: SocketAddrV4,
}

impl Control {
    pub fn new(ip: Ipv4Addr) -> io::Result<Control> {
        Ok(Control { sock: udp(64 << 10)?, to: SocketAddrV4::new(ip, PORT_CMD) })
    }

    /// Ask the radio for its discovery reply (unicast).
    pub fn probe(&self, wait: Duration) -> io::Result<Option<Reply>> {
        self.drain()?;
        self.sock.send_to(&proto::discovery(), SocketAddrV4::new(*self.to.ip(), PORT_DATA))?;
        self.reply(wait)
    }

    /// Write a register and wait for the radio's reply (60 ms, 3 attempts).
    pub fn write(&self, addr: u8, data: u32) -> io::Result<Reply> {
        let pkt = proto::command(addr, data);
        for _ in 0..3 {
            self.drain()?;
            self.sock.send_to(&pkt, self.to)?;
            if let Some(r) = self.reply(Duration::from_millis(60))? {
                return Ok(r);
            }
        }
        Err(io::Error::new(io::ErrorKind::TimedOut, format!("no reply to command 0x{addr:02x}")))
    }

    fn drain(&self) -> io::Result<()> {
        self.sock.set_nonblocking(true)?;
        let mut buf = [0u8; 2048];
        while self.sock.recv_from(&mut buf).is_ok() {}
        self.sock.set_nonblocking(false)
    }

    fn reply(&self, wait: Duration) -> io::Result<Option<Reply>> {
        let end = Instant::now() + wait;
        let mut buf = [0u8; 2048];
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            self.sock.set_read_timeout(Some(left))?;
            match self.sock.recv_from(&mut buf) {
                Ok((n, SocketAddr::V4(a))) if a.ip() == self.to.ip() && n >= PACKET_LEN => {
                    if let Some(r) = Reply::parse(&buf[..n]) {
                        return Ok(Some(r));
                    }
                }
                Ok(_) => {}
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                    return Ok(None);
                }
                Err(e) => return Err(e),
            }
        }
    }
}

/// What arrived on the stream socket.
pub enum Packet<'a> {
    /// A `KOD1` stream datagram.
    Stream(&'a [u8]),
    /// An `HLS1` status datagram.
    Status(&'a [u8]),
    /// A command reply (to a keepalive sent from this socket).
    Reply,
    Other,
}

/// The stream socket.
pub struct Stream {
    sock: UdpSocket,
    radio: Ipv4Addr,
    buf: Box<[u8; 2048]>,
    /// The read timeout the socket has (set only when it changes: a system call each time, and recv runs once per
    /// datagram, thousands a second).
    timeout: Option<Duration>,
}

impl Stream {
    pub fn new(radio: Ipv4Addr) -> io::Result<Stream> {
        Ok(Stream { sock: udp(8 << 20)?, radio, buf: Box::new([0u8; 2048]), timeout: None })
    }

    /// A second handle on the same socket, for the thread that sends keepalives.
    pub fn sender(&self) -> io::Result<StreamSender> {
        Ok(StreamSender { sock: self.sock.try_clone()?, radio: self.radio })
    }

    pub fn recv(&mut self, timeout: Duration) -> io::Result<Option<Packet<'_>>> {
        if self.timeout != Some(timeout) {
            self.sock.set_read_timeout(Some(timeout))?;
            self.timeout = Some(timeout);
        }
        let (n, from) = match self.sock.recv_from(&mut self.buf[..]) {
            Ok(x) => x,
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => return Ok(None),
            Err(e) => return Err(e),
        };
        let SocketAddr::V4(from) = from else { return Ok(Some(Packet::Other)) };
        if *from.ip() != self.radio {
            return Ok(Some(Packet::Other));
        }
        let d = &self.buf[..n];
        Ok(Some(if d.starts_with(b"KOD1") {
            Packet::Stream(d)
        } else if d.starts_with(b"HLS1") {
            Packet::Status(d)
        } else if d.starts_with(&[0xef, 0xfe]) {
            Packet::Reply
        } else {
            Packet::Other
        }))
    }
}

/// Sends from the stream socket: run/stop and keepalives (fire and forget; replies land on the stream socket).
pub struct StreamSender {
    sock: UdpSocket,
    radio: Ipv4Addr,
}

impl StreamSender {
    pub fn try_clone(&self) -> io::Result<StreamSender> {
        Ok(StreamSender { sock: self.sock.try_clone()?, radio: self.radio })
    }

    pub fn run(&self, on: bool, watchdog: bool) -> io::Result<()> {
        self.sock.send_to(&proto::run(on, watchdog), SocketAddrV4::new(self.radio, PORT_DATA)).map(|_| ())
    }

    /// A datagram to the radio's data port (`HLT1`).
    pub fn data(&self, d: &[u8]) -> io::Result<()> {
        self.sock.send_to(d, SocketAddrV4::new(self.radio, PORT_DATA)).map(|_| ())
    }

    /// A register write from the stream socket, without waiting for the reply.
    pub fn command(&self, addr: u8, data: u32) -> io::Result<()> {
        self.sock.send_to(&proto::command(addr, data), SocketAddrV4::new(self.radio, PORT_CMD)).map(|_| ())
    }
}
