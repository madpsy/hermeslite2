//! Sockets: discovery, the command channel (port 1025, one command in flight, reply awaited) and the stream
//! socket (receives the stream; sends run/stop and keepalives, so the radio sees one host address and port).

use crate::proto::{self, Found, PACKET_LEN, PORT_CMD, PORT_DATA, Reply};
use socket2::{Domain, Protocol, Socket, Type};
use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant, SystemTime};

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
                if let Some(reply) = Reply::parse(&buf[..n]) {
                    merge(&mut found, *a.ip(), reply);
                }
            }
            Ok(_) => {}
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => break,
            Err(e) => return Err(e),
        }
    }
    Ok(found)
}

/// A discovery reply into the radios found: one entry a MAC (the first to answer), noting another radio that
/// answers with the same.
fn merge(found: &mut Vec<Found>, ip: Ipv4Addr, reply: Reply) {
    match found.iter_mut().find(|f| f.reply.mac == reply.mac) {
        Some(f) => {
            if f.is_twin(ip, &reply) {
                f.twin = Some(ip);
            }
        }
        None => found.push(Found { ip, reply, twin: None }),
    }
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

/// The stream socket. Each datagram's arrival is the kernel's time of it where the system gives one (Linux, macOS),
/// not when this thread got to it: the thread decodes and runs the receivers between reads, so a datagram can wait in
/// the socket for milliseconds, and its arrival is what places the radio's ticks in time.
pub struct Stream {
    sock: UdpSocket,
    radio: Ipv4Addr,
    buf: Box<[u8; 2048]>,
    /// The read timeout the socket has (set only when it changes: a system call each time, and recv runs once per
    /// datagram, thousands a second).
    timeout: Option<Duration>,
}

/// Datagrams read together (`Stream::recv_batch`), with their arrival times.
pub struct Batch {
    buf: Box<[u8]>,
    /// The radio's: which slot of `buf`, how long, when it arrived.
    got: Vec<(usize, usize, SystemTime)>,
}

/// The most read at once, and the room for each.
const BATCH: usize = 64;
const SLOT: usize = 2048;

impl Default for Batch {
    fn default() -> Batch {
        Batch { buf: vec![0; BATCH * SLOT].into(), got: Vec::with_capacity(BATCH) }
    }
}

impl Batch {
    /// In the order they came.
    pub fn iter(&self) -> impl Iterator<Item = (Packet<'_>, SystemTime)> {
        self.got.iter().map(|&(i, n, at)| (Packet::of(&self.buf[i * SLOT..i * SLOT + n]), at))
    }
}

impl<'a> Packet<'a> {
    fn of(d: &'a [u8]) -> Packet<'a> {
        if d.starts_with(b"KOD1") {
            Packet::Stream(d)
        } else if d.starts_with(b"HLS1") {
            Packet::Status(d)
        } else if d.starts_with(&[0xef, 0xfe]) {
            Packet::Reply
        } else {
            Packet::Other
        }
    }
}

impl Stream {
    pub fn new(radio: Ipv4Addr) -> io::Result<Stream> {
        let sock = udp(8 << 20)?;
        stamps::enable(&sock);
        Ok(Stream { sock, radio, buf: Box::new([0u8; 2048]), timeout: None })
    }

    /// The port it listens on.
    pub fn port(&self) -> u16 {
        self.sock.local_addr().map_or(0, |a| a.port())
    }

    /// A second handle on the same socket, for the thread that sends keepalives.
    pub fn sender(&self) -> io::Result<StreamSender> {
        Ok(StreamSender { sock: self.sock.try_clone()?, radio: self.radio })
    }

    pub fn recv(&mut self, timeout: Duration) -> io::Result<Option<Packet<'_>>> {
        Ok(self.recv_at(timeout)?.map(|(p, _)| p))
    }

    /// A datagram and when it arrived: the kernel's time of it, else now (UTC, this machine's clock).
    pub fn recv_at(&mut self, timeout: Duration) -> io::Result<Option<(Packet<'_>, SystemTime)>> {
        if self.timeout != Some(timeout) {
            self.sock.set_read_timeout(Some(timeout))?;
            self.timeout = Some(timeout);
        }
        let (n, from, at) = match stamps::recv(&self.sock, &mut self.buf[..]) {
            Ok(x) => x,
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => return Ok(None),
            Err(e) => return Err(e),
        };
        let at = at.unwrap_or_else(SystemTime::now);
        let SocketAddr::V4(from) = from else { return Ok(Some((Packet::Other, at))) };
        if *from.ip() != self.radio {
            return Ok(Some((Packet::Other, at)));
        }
        Ok(Some((Packet::of(&self.buf[..n]), at)))
    }

    /// What has arrived, up to a batch of it, in one system call where there is one for that (Linux; elsewhere one
    /// datagram a call): waits for the first at most `timeout`. The radio sends thousands a second, so reading them
    /// one by one is a good part of what they cost.
    pub fn recv_batch(&mut self, timeout: Duration, b: &mut Batch) -> io::Result<()> {
        b.got.clear();
        #[cfg(target_os = "linux")]
        {
            if self.timeout != Some(timeout) {
                self.sock.set_read_timeout(Some(timeout))?;
                self.timeout = Some(timeout);
            }
            let (radio, got) = (self.radio, &mut b.got);
            let r = stamps::recv_many(&self.sock, &mut b.buf, |i, n, from, at| {
                if matches!(from, SocketAddr::V4(a) if *a.ip() == radio) {
                    got.push((i, n, at.unwrap_or_else(SystemTime::now)));
                }
            });
            match r {
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => Ok(()),
                r => r,
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            if let Some((Packet::Stream(d) | Packet::Status(d), at)) = self.recv_at(timeout)? {
                b.buf[..d.len()].copy_from_slice(d);
                b.got.push((0, d.len(), at));
            }
            Ok(())
        }
    }
}

/// Datagrams with the kernel's time of arrival: `SO_TIMESTAMPNS` (Linux, ns) or `SO_TIMESTAMP` (macOS, µs); elsewhere
/// (or if the system doesn't give one) none, and the caller takes the time it read it.
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod stamps {
    use std::io;
    use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
    use std::os::fd::AsRawFd;
    use std::time::{Duration, SystemTime};

    #[cfg(target_os = "linux")]
    const OPT: libc::c_int = libc::SO_TIMESTAMPNS;
    #[cfg(target_os = "macos")]
    const OPT: libc::c_int = libc::SO_TIMESTAMP;

    /// (Linux turns its arrival stamps on for the whole system in the background when the first socket asks: until
    /// then, a few ms, a datagram is stamped when it's read, as if there were none.)
    pub fn enable(sock: &UdpSocket) {
        let on: libc::c_int = 1;
        // SAFETY: a valid socket and an int option.
        let r = unsafe {
            libc::setsockopt(
                sock.as_raw_fd(),
                libc::SOL_SOCKET,
                OPT,
                (&raw const on).cast(),
                size_of::<libc::c_int>() as libc::socklen_t,
            )
        };
        if r != 0 {
            tracing::debug!(
                "stream socket: no kernel arrival times ({}): the time read is used",
                io::Error::last_os_error()
            );
        }
    }

    pub fn recv(sock: &UdpSocket, buf: &mut [u8]) -> io::Result<(usize, SocketAddr, Option<SystemTime>)> {
        // SAFETY: plain C structs, zero is a valid value of each.
        let mut addr: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
        let mut iov = libc::iovec { iov_base: buf.as_mut_ptr().cast(), iov_len: buf.len() };
        let mut control = [0u64; 16];
        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_name = (&raw mut addr).cast();
        msg.msg_namelen = size_of::<libc::sockaddr_storage>() as libc::socklen_t;
        msg.msg_iov = &raw mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = size_of_val(&control) as _;
        // SAFETY: msg points at the buffers above, which outlive the call.
        let n = unsafe { libc::recvmsg(sock.as_raw_fd(), &raw mut msg, 0) };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: as recvmsg filled it in, its buffers still here.
        let (from, at) = unsafe { said(&addr, &msg) };
        Ok((n as usize, from, at))
    }

    /// The first datagram (waited for as the socket's timeout says) and those behind it already, one to each `SLOT`
    /// of `buf`: `f` has each one's slot, length, sender and arrival.
    #[cfg(target_os = "linux")]
    pub fn recv_many(
        sock: &UdpSocket,
        buf: &mut [u8],
        mut f: impl FnMut(usize, usize, SocketAddr, Option<SystemTime>),
    ) -> io::Result<()> {
        use super::{BATCH, SLOT};
        assert!(buf.len() >= BATCH * SLOT);
        // SAFETY: plain C structs, zero is a valid value of each.
        let mut addrs: [libc::sockaddr_storage; BATCH] = unsafe { std::mem::zeroed() };
        let mut iovs: [libc::iovec; BATCH] = unsafe { std::mem::zeroed() };
        let mut msgs: [libc::mmsghdr; BATCH] = unsafe { std::mem::zeroed() };
        let mut control = [[0u64; 8]; BATCH];
        for (i, b) in buf.chunks_exact_mut(SLOT).take(BATCH).enumerate() {
            iovs[i] = libc::iovec { iov_base: b.as_mut_ptr().cast(), iov_len: SLOT };
            let m = &mut msgs[i].msg_hdr;
            m.msg_name = (&raw mut addrs[i]).cast();
            m.msg_namelen = size_of::<libc::sockaddr_storage>() as libc::socklen_t;
            m.msg_iov = &raw mut iovs[i];
            m.msg_iovlen = 1;
            m.msg_control = control[i].as_mut_ptr().cast();
            m.msg_controllen = size_of_val(&control[i]) as _;
        }
        // SAFETY: every message points at its own buffers above, which outlive the call.
        let n = unsafe {
            libc::recvmmsg(
                sock.as_raw_fd(),
                msgs.as_mut_ptr(),
                BATCH as libc::c_uint,
                libc::MSG_WAITFORONE as _,
                std::ptr::null_mut(),
            )
        };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        for i in 0..n as usize {
            // SAFETY: as recvmmsg filled it in, its buffers still here.
            let (from, at) = unsafe { said(&addrs[i], &msgs[i].msg_hdr) };
            f(i, msgs[i].msg_len as usize, from, at);
        }
        Ok(())
    }

    /// Who sent a message and when it arrived.
    ///
    /// # Safety
    /// `msg` is as recvmsg filled it in, the buffers it points at still there.
    unsafe fn said(addr: &libc::sockaddr_storage, msg: &libc::msghdr) -> (SocketAddr, Option<SystemTime>) {
        let from = if addr.ss_family as libc::c_int == libc::AF_INET {
            // SAFETY: an AF_INET address is a sockaddr_in.
            let a = unsafe { &*(&raw const *addr).cast::<libc::sockaddr_in>() };
            SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::from(u32::from_be(a.sin_addr.s_addr)), u16::from_be(a.sin_port)))
        } else {
            SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0))
        };
        let mut at = None;
        // SAFETY: walking the control messages recvmsg filled in, within msg_controllen.
        unsafe {
            let mut c = libc::CMSG_FIRSTHDR(msg);
            while !c.is_null() {
                if (*c).cmsg_level == libc::SOL_SOCKET {
                    #[cfg(target_os = "linux")]
                    if (*c).cmsg_type == libc::SCM_TIMESTAMPNS {
                        let t: libc::timespec = std::ptr::read_unaligned(libc::CMSG_DATA(c).cast());
                        at = since_epoch(t.tv_sec as i64, t.tv_nsec as u32);
                    }
                    #[cfg(target_os = "macos")]
                    if (*c).cmsg_type == libc::SCM_TIMESTAMP {
                        let t: libc::timeval = std::ptr::read_unaligned(libc::CMSG_DATA(c).cast());
                        at = since_epoch(t.tv_sec as i64, t.tv_usec as u32 * 1000);
                    }
                }
                c = libc::CMSG_NXTHDR(msg, c);
            }
        }
        (from, at)
    }

    fn since_epoch(s: i64, ns: u32) -> Option<SystemTime> {
        (s > 0).then(|| SystemTime::UNIX_EPOCH + Duration::new(s as u64, ns))
    }
}

/// Windows: Winsock's receive timestamps (`SIO_TIMESTAMPING`, Windows 10 2004 and later), read with `WSARecvMsg`:
/// the performance counter at the datagram's arrival, put on the system clock by the counter's reading now.
#[cfg(windows)]
mod stamps {
    use std::io;
    use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
    use std::os::windows::io::AsRawSocket;
    use std::sync::OnceLock;
    use std::time::{Duration, SystemTime};
    use windows_sys::Win32::Networking::WinSock as ws;
    use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

    /// `WSARecvMsg` (an extension function: asked for once, through a socket).
    static RECVMSG: OnceLock<ws::LPFN_WSARECVMSG> = OnceLock::new();

    pub fn enable(sock: &UdpSocket) {
        let s = sock.as_raw_socket() as ws::SOCKET;
        let mut got = 0u32;
        RECVMSG.get_or_init(|| {
            let mut f: ws::LPFN_WSARECVMSG = None;
            let id = ws::WSAID_WSARECVMSG;
            // SAFETY: the documented way to get WSARecvMsg: a GUID in, a function pointer out.
            let r = unsafe {
                ws::WSAIoctl(
                    s,
                    ws::SIO_GET_EXTENSION_FUNCTION_POINTER,
                    (&raw const id).cast(),
                    size_of_val(&id) as u32,
                    (&raw mut f).cast(),
                    size_of_val(&f) as u32,
                    &raw mut got,
                    std::ptr::null_mut(),
                    None,
                )
            };
            if r == 0 { f } else { None }
        });
        let cfg = ws::TIMESTAMPING_CONFIG { Flags: ws::TIMESTAMPING_FLAG_RX, TxTimestampsBuffered: 0 };
        // SAFETY: a valid socket, the config struct in, nothing out.
        let r = unsafe {
            ws::WSAIoctl(
                s,
                ws::SIO_TIMESTAMPING,
                (&raw const cfg).cast(),
                size_of_val(&cfg) as u32,
                std::ptr::null_mut(),
                0,
                &raw mut got,
                std::ptr::null_mut(),
                None,
            )
        };
        if r != 0 {
            tracing::debug!(
                "stream socket: no kernel arrival times ({}): the time read is used",
                io::Error::last_os_error()
            );
        }
    }

    pub fn recv(sock: &UdpSocket, buf: &mut [u8]) -> io::Result<(usize, SocketAddr, Option<SystemTime>)> {
        let Some(Some(recvmsg)) = RECVMSG.get().copied() else {
            return sock.recv_from(buf).map(|(n, a)| (n, a, None));
        };
        let mut addr = ws::SOCKADDR_IN::default();
        let mut data = ws::WSABUF { len: buf.len() as u32, buf: buf.as_mut_ptr() };
        let mut control = [0u64; 16];
        let mut msg = ws::WSAMSG {
            name: (&raw mut addr).cast(),
            namelen: size_of::<ws::SOCKADDR_IN>() as i32,
            lpBuffers: &raw mut data,
            dwBufferCount: 1,
            Control: ws::WSABUF { len: size_of_val(&control) as u32, buf: control.as_mut_ptr().cast() },
            dwFlags: 0,
        };
        let mut n = 0u32;
        // SAFETY: msg points at the buffers above, which outlive the call; no overlapped I/O (the socket's read
        // timeout applies, as to recv_from).
        let r = unsafe {
            recvmsg(sock.as_raw_socket() as ws::SOCKET, &raw mut msg, &raw mut n, std::ptr::null_mut(), None)
        };
        if r != 0 {
            // SAFETY: no arguments.
            return Err(io::Error::from_raw_os_error(unsafe { ws::WSAGetLastError() }));
        }
        let from = if addr.sin_family == ws::AF_INET {
            // SAFETY: every view of the address union is plain bytes.
            SocketAddr::V4(SocketAddrV4::new(
                Ipv4Addr::from(u32::from_be(unsafe { addr.sin_addr.S_un.S_addr })),
                u16::from_be(addr.sin_port),
            ))
        } else {
            SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0))
        };
        // (the control messages: a header, its data at the next 8-byte boundary, the next at the one after it)
        let bytes = msg.Control.len as usize;
        let base = control.as_ptr().cast::<u8>();
        let (hdr, mut off, mut qpc) = (size_of::<ws::CMSGHDR>(), 0usize, None);
        while off + hdr <= bytes {
            // SAFETY: within the control buffer, as the system filled it in.
            let h: ws::CMSGHDR = unsafe { std::ptr::read_unaligned(base.add(off).cast()) };
            if h.cmsg_len < hdr || off + h.cmsg_len > bytes {
                break;
            }
            if h.cmsg_level == ws::SOL_SOCKET
                && h.cmsg_type == ws::SO_TIMESTAMP as i32
                && h.cmsg_len >= hdr.next_multiple_of(8) + 8
            {
                // SAFETY: an SO_TIMESTAMP message holds a u64 after its header.
                qpc = Some(unsafe { std::ptr::read_unaligned(base.add(off + hdr.next_multiple_of(8)).cast::<u64>()) });
            }
            off += h.cmsg_len.next_multiple_of(8);
        }
        Ok((n as usize, from, qpc.and_then(on_clock)))
    }

    /// A performance-counter reading on the system clock: now, less how long ago the counter read it.
    fn on_clock(at: u64) -> Option<SystemTime> {
        let (mut now, mut hz) = (0i64, 0i64);
        // SAFETY: two out-parameters.
        if unsafe { QueryPerformanceCounter(&raw mut now) } == 0
            || unsafe { QueryPerformanceFrequency(&raw mut hz) } == 0
            || hz <= 0
        {
            return None;
        }
        let ago = (now as u64).checked_sub(at)?;
        let wall = SystemTime::now();
        wall.checked_sub(Duration::from_secs_f64(ago as f64 / hz as f64))
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod stamps {
    use std::io;
    use std::net::{SocketAddr, UdpSocket};
    use std::time::SystemTime;

    pub fn enable(_: &UdpSocket) {}

    pub fn recv(sock: &UdpSocket, buf: &mut [u8]) -> io::Result<(usize, SocketAddr, Option<SystemTime>)> {
        sock.recv_from(buf).map(|(n, a)| (n, a, None))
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

#[cfg(test)]
mod stamp_tests {
    use super::*;

    /// The stream socket's arrival time is the system's, not when it was read: a datagram left 80 ms in the socket
    /// arrived 80 ms before the read (Linux, macOS, Windows).
    #[test]
    fn arrival_is_the_kernels_time() {
        let mut st = Stream::new(Ipv4Addr::LOCALHOST).unwrap();
        let port = st.sock.local_addr().unwrap().port();
        let tx = UdpSocket::bind("127.0.0.1:0").unwrap();
        // (Linux's stamps come on in the background, the first time a socket asks for them)
        std::thread::sleep(Duration::from_millis(50));
        let before = std::time::SystemTime::now();
        tx.send_to(b"KOD1 a test datagram", ("127.0.0.1", port)).unwrap();
        std::thread::sleep(Duration::from_millis(80));
        let (p, at) = st.recv_at(Duration::from_secs(1)).unwrap().expect("the datagram");
        assert!(matches!(p, Packet::Stream(_)));
        let read = std::time::SystemTime::now();
        let waited = read.duration_since(at).expect("arrived before it was read");
        assert!(
            waited >= Duration::from_millis(60),
            "arrival {waited:?} before the read: the read time, not the kernel's"
        );
        let late = at.duration_since(before).unwrap_or_default();
        assert!(late < Duration::from_millis(20), "arrival {late:?} after it was sent");
        // Many at once: in order, each with its own arrival, another sender's left out.
        for k in 0..100u8 {
            tx.send_to(&[b"KOD1", &[k; 5][..]].concat(), ("127.0.0.1", port)).unwrap();
            if k == 49 {
                std::thread::sleep(Duration::from_millis(30));
            }
        }
        let (mut b, mut got) = (Batch::default(), Vec::new());
        while got.len() < 100 {
            st.recv_batch(Duration::from_secs(1), &mut b).unwrap();
            assert!(b.iter().count() > 0, "{} of 100 came", got.len());
            got.extend(b.iter().map(|(p, at)| match p {
                Packet::Stream(d) => (d.len(), d[4], at),
                _ => panic!("not the stream's"),
            }));
        }
        assert!(got.iter().enumerate().all(|(k, g)| g.0 == 9 && g.1 == k as u8), "in order, whole");
        assert!(got.windows(2).all(|w| w[1].2 >= w[0].2));
        assert!(got[50].2.duration_since(got[49].2).unwrap() >= Duration::from_millis(29), "each its own arrival");
        st.recv_batch(Duration::from_millis(20), &mut b).unwrap();
        assert_eq!(b.iter().count(), 0, "a timeout is none, not an error");
        // (a timeout is no datagram, not an error)
        assert!(st.recv_at(Duration::from_millis(20)).unwrap().is_none());
    }
}
