//! The operator's other loggers, each sent every QSO as the services are (`services`): on the web (Cloudlog,
//! Wavelog, HRDLog.net), which answer, and on the operator's own computers (N1MM+'s contact broadcast, N3FJP's
//! programs, DXKeeper, plain ADIF over UDP or TCP), which don't: they take a QSO and never say whether they logged it.
//!
//! With those, trying again could log a QSO twice, so what matters is how far a try got. Nothing connected, or the
//! computer said nothing is listening: it can't have arrived, and it's tried again for as long as it takes. Sent, and
//! the connection closed properly: sent. Anything between (cut off while it went): it may be there, so it's given
//! up at once (`Outcome::Unsure`) for the operator to look (`station::upload` keeps that over a restart too).
//!
//! Where each one's interface comes from:
//! - Cloudlog and Wavelog: their API (`/index.php/api/qso`, a JSON POST of the key, the station location's id and
//!   the QSO as ADIF); a QSO they have already is refused as a duplicate, which here is done. The test is
//!   `api/auth` (is the key good, and may it write) and `api/station_info` (the locations to choose from).
//! - HRDLog.net: NewEntry.aspx, a form POST; `<insert>1` added, `<insert>0` there already, `<error>` why not. Its
//!   server's encryption is of a kind this program's TLS no longer has (CBC and RSA suites only), so it's plain HTTP.
//! - N1MM+: "External UDP Broadcasts", the `<contactinfo>` datagram (port 12060).
//! - N3FJP: "Application Program Interface", TCP port 1100: `ADDADIFRECORD`, of API 2.0 (May 2022) and later.
//! - DXKeeper: "TCP/IP Directives", the port after DXLab's base port (52000): one directive to a connection, which
//!   DXKeeper then closes; `externallog` for a QSO, and for the test `check`, which only filters its log display.

use super::services::{self, Answer, brief};
use super::{Outcome, settle};
use serde_json::{Map, Value, json};
use station::Db;
use station::adif::{self, Fields};
use station::upload::{self, Job, Service};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

/// A program on the operator's network has this long to take a connection, or a QSO, or answer.
const WAIT: Duration = if cfg!(test) { Duration::from_millis(300) } else { Duration::from_secs(5) };
/// How long "nothing is listening there" takes to come back for a datagram.
const REFUSED_WAIT: Duration = Duration::from_millis(300);
/// One of these not running is tried again at least this often, and never given up: it costs nothing to ask.
const LOCAL_RETRY_MS: i64 = 300_000;

const HRDLOG: &str = "http://robot.hrdlog.net/NewEntry.aspx";

pub fn is(service: &str) -> bool {
    matches!(service, "cloudlog" | "wavelog" | "hrdlog") || upload::one_way(service)
}

pub fn name(service: &str) -> &'static str {
    match service {
        "cloudlog" => "Cloudlog",
        "wavelog" => "Wavelog",
        "hrdlog" => "HRDLog.net",
        "n1mm" => "the N1MM+ listener",
        "n3fjp" => "N3FJP",
        "dxkeeper" => "DXKeeper",
        _ => "the ADIF listener",
    }
}

/// The port a logger listens on unless told otherwise (DXKeeper's: its base port, as its settings show it).
pub fn default_port(service: &str) -> u16 {
    match service {
        "n1mm" => 12060,
        "n3fjp" => 1100,
        "dxkeeper" => 52000,
        _ => 2333,
    }
}

/// An account's setting checked (its text already short and plain).
pub fn check(service: &str, k: &str, v: &str) -> Result<String, String> {
    if v.is_empty() || !is(service) {
        return Ok(v.into());
    }
    match k {
        "url" => base_url(v),
        "station_id" if !v.bytes().all(|b| b.is_ascii_digit()) => {
            Err("the station location's ID is a number: press Test to choose from yours".into())
        }
        "port" => match v.parse::<u16>() {
            Ok(p) if p > 0 && !(service == "dxkeeper" && p == u16::MAX) => Ok(p.to_string()),
            _ => Err("the port is a number from 1 to 65535".into()),
        },
        "host" if v.len() > 253 || !v.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_:".contains(&b)) => {
            Err("the computer is its address or name, without a port (192.168.1.20, shack-pc)".into())
        }
        "proto" if v != "udp" && v != "tcp" => Err("UDP or TCP".into()),
        _ => Ok(v.into()),
    }
}

/// What a logger needs before it can be switched on (None: it has it).
pub fn missing(service: &str, s: &Service) -> Option<&'static str> {
    let has = |k: &str| !s.text(k).is_empty();
    match service {
        "cloudlog" | "wavelog" if !has("url") => Some("its address is needed (https://log.example.org)"),
        "cloudlog" | "wavelog" if !has("api_key") => Some("its API key is needed"),
        "cloudlog" | "wavelog" if !has("station_id") => Some("press Test, then choose the station location"),
        "hrdlog" if s.callsign().is_empty() => Some("the callsign registered on HRDLog.net is needed"),
        "hrdlog" if !has("code") => Some("its upload code is needed"),
        "n1mm" | "n3fjp" | "dxkeeper" | "adif" if !has("host") => {
            Some("the computer it runs on is needed (its address or name)")
        }
        _ => None,
    }
}

/// How a try went, and whether the logger couldn't be reached at all (so the rest waiting for it needn't be tried).
struct Went {
    o: Outcome,
    down: bool,
}

fn down(m: String) -> Went {
    Went { o: Outcome::Retry(m), down: true }
}

fn was(o: Outcome) -> Went {
    Went { o, down: false }
}

/// What's due for a logger, sent, oldest first: true if anything changed.
pub fn pass(db: &Db, s: &Service, jobs: &[Job], stopping: &dyn Fn() -> bool) -> bool {
    let one_way = upload::one_way(&s.service);
    // (DXKeeper opens its port anew after each)
    let gap = Duration::from_millis(match s.service.as_str() {
        _ if cfg!(test) => 20,
        "dxkeeper" => 1500,
        _ if one_way => 100,
        _ => 500,
    });
    let mut changed = false;
    for (i, j) in jobs.iter().take(30).enumerate() {
        if stopping() {
            break;
        }
        if i > 0 {
            std::thread::sleep(gap);
        }
        if j.kind != "send" {
            settle(db, s, j, Outcome::Reject("it can't be asked to delete".into()));
            continue;
        }
        if one_way && !db.log_job_begin(j) {
            continue;
        }
        let went = send(s, j);
        changed = true;
        match went {
            Went { o: Outcome::Retry(m), down: true } => {
                settle(db, s, j, Outcome::Retry(m.clone()));
                for rest in &jobs[i + 1..] {
                    settle(db, s, rest, Outcome::Retry(m.clone()));
                }
                break;
            }
            Went { o, .. } => {
                if settle(db, s, j, o) {
                    break;
                }
            }
        }
    }
    changed
}

/// How long until a logger is tried again.
pub fn again_ms(service: &str, tries: i64) -> i64 {
    let ms = upload::backoff_ms(tries);
    if upload::one_way(service) { ms.min(LOCAL_RETRY_MS) } else { ms }
}

fn send(s: &Service, j: &Job) -> Went {
    let f = &j.fields;
    match s.service.as_str() {
        "cloudlog" | "wavelog" => cloudlog_send(s, f),
        "hrdlog" => hrdlog_send(HRDLOG, s, f),
        "n1mm" => udp_send(s, n1mm_contact(f, &id_of(j)).as_bytes()),
        "n3fjp" => n3fjp_send(s, f),
        "dxkeeper" => dxkeeper_send(s, f),
        "adif" if s.text("proto") == "tcp" => adif_tcp_send(s, f),
        "adif" => udp_send(s, plain_record(f).as_bytes()),
        _ => was(Outcome::Reject("no such logger".into())),
    }
}

/// A station location of a Cloudlog or Wavelog account.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Location {
    pub id: String,
    pub name: String,
    pub call: String,
}

/// A logger tried with nothing logged: what it said, and the locations a Cloudlog or Wavelog has to choose from.
pub fn test(s: &Service, call: &str) -> (Result<String, String>, Vec<Location>) {
    let r = match s.service.as_str() {
        "cloudlog" | "wavelog" => return cloudlog_test(s, call),
        "hrdlog" => hrdlog_test(HRDLOG, s),
        "n1mm" => udp_test(s, n1mm_hello(call).as_bytes()),
        "n3fjp" => n3fjp_open(s)
            .map(|(_, p)| format!("Reached {} {} on {}.", p.program, p.version, at(s)))
            .map_err(|w| said(&w.o)),
        "dxkeeper" => dxkeeper_test(s, call),
        "adif" if s.text("proto") == "tcp" => tcp(s).map(|_| format!("Reached: something is listening on {}.", at(s))),
        "adif" => udp_test(s, adif::write_adi(&[], station::now_ms(), env!("CARGO_PKG_VERSION")).as_bytes()),
        _ => Err("no such logger".into()),
    };
    (r, vec![])
}

fn said(o: &Outcome) -> String {
    match o {
        Outcome::Sent(_) => String::new(),
        Outcome::Retry(m) | Outcome::Reject(m) | Outcome::Hold(m) | Outcome::Unsure(m) => m.clone(),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The operator's own computers

fn host(s: &Service) -> String {
    s.text("host")
}

/// The port to go to: DXKeeper's is the one after the base port its settings show.
fn port(s: &Service) -> u16 {
    let p = s.text("port").parse().unwrap_or_else(|_| default_port(&s.service));
    if s.service == "dxkeeper" { p.saturating_add(1) } else { p }
}

fn at(s: &Service) -> String {
    format!("{} port {}", host(s), port(s))
}

/// What to look at when nothing is listening.
fn is_it_on(service: &str) -> &'static str {
    match service {
        "n3fjp" => {
            "is it running, with TCP API Enabled ticked in Settings > Application Program Interface, and is that its port?"
        }
        "dxkeeper" => "is it running, and is that its base port (Configuration > Defaults > Network Service)?",
        _ => "is the program running, and is that its port?",
    }
}

fn no_one(s: &Service) -> String {
    format!("nothing is listening on {}: {}", at(s), is_it_on(&s.service))
}

fn resolve(s: &Service) -> Result<Vec<SocketAddr>, String> {
    let h = host(s);
    let a: Vec<SocketAddr> = (h.as_str(), port(s))
        .to_socket_addrs()
        .map_err(|_| format!("no computer called {h} was found: try its address"))?
        .collect();
    if a.is_empty() { Err(format!("no computer called {h} was found: try its address")) } else { Ok(a) }
}

fn refused(k: ErrorKind) -> bool {
    // (Windows says "reset" for a datagram's)
    matches!(k, ErrorKind::ConnectionRefused | ErrorKind::ConnectionReset)
}

/// Connected: or, in the operator's words, why not (each of them before anything was sent).
fn tcp(s: &Service) -> Result<TcpStream, String> {
    let mut why = String::new();
    for a in resolve(s)? {
        match TcpStream::connect_timeout(&a, WAIT) {
            Ok(c) => {
                let _ = c.set_read_timeout(Some(WAIT));
                let _ = c.set_write_timeout(Some(WAIT));
                let _ = c.set_nodelay(true);
                return Ok(c);
            }
            Err(e) if refused(e.kind()) => why = no_one(s),
            Err(e) if e.kind() == ErrorKind::TimedOut => {
                why = format!(
                    "{} didn't answer: is that computer on, and does its firewall let port {} in?",
                    host(s),
                    port(s)
                )
            }
            Err(e) => why = format!("couldn't reach {} ({})", at(s), e.kind()),
        }
    }
    Err(why)
}

const CUT: &str =
    "the connection was cut as it was being sent, so it may or may not be there: look before sending it again";

/// All of it written: or whether any of it went.
fn write(c: &mut TcpStream, mut b: &[u8]) -> Result<(), Went> {
    let mut gone = false;
    while !b.is_empty() {
        match c.write(b) {
            Ok(n) if n > 0 => {
                gone = true;
                b = &b[n..];
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            _ if gone => return Err(was(Outcome::Unsure(CUT.into()))),
            _ => return Err(down("the connection closed before anything was sent".into())),
        }
    }
    Ok(())
}

/// Its end of the connection, waited for no longer than `t` (what it says meanwhile read: closing on unread words
/// would cut off ours): false if it was cut off rather than closed.
fn linger(c: &mut TcpStream, t: Duration) -> bool {
    let end = Instant::now() + t;
    let mut b = [0u8; 4096];
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() || c.set_read_timeout(Some(left)).is_err() {
            return true;
        }
        match c.read(&mut b) {
            Ok(0) => return true,
            Ok(_) => {}
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => return true,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
}

fn sent() -> Went {
    was(Outcome::Sent(Map::new()))
}

/// A socket to a program that listens to datagrams, connected, so that "nothing is listening there" comes back.
fn udp(s: &Service) -> Result<UdpSocket, String> {
    let a = resolve(s)?[0];
    let u = UdpSocket::bind(if a.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }).map_err(|e| e.to_string())?;
    let _ = u.set_broadcast(true);
    u.connect(a).map_err(|e| format!("couldn't reach {} ({})", at(s), e.kind()))?;
    let _ = u.set_read_timeout(Some(REFUSED_WAIT));
    Ok(u)
}

fn udp_say(s: &Service, b: &[u8]) -> Result<SocketAddr, String> {
    let u = udp(s)?;
    let no = |e: std::io::Error| {
        if refused(e.kind()) { no_one(s) } else { format!("couldn't send to {} ({})", at(s), e.kind()) }
    };
    u.send(b).map_err(no)?;
    match u.recv(&mut [0u8; 64]) {
        Err(e) if refused(e.kind()) => Err(no_one(s)),
        _ => u.peer_addr().map_err(|e| e.to_string()),
    }
}

fn udp_send(s: &Service, b: &[u8]) -> Went {
    match udp_say(s, b) {
        Ok(_) => sent(),
        Err(m) => down(m),
    }
}

/// A datagram that logs nothing, sent: all that can be learnt is whether the port is shut.
fn udp_test(s: &Service, b: &[u8]) -> Result<String, String> {
    let a = udp_say(s, b)?;
    let ip = a.ip().to_canonical();
    Ok(if ip.is_loopback() {
        format!(
            "Reached: a program is listening on {}. It never answers, so check your next QSO shows up in it.",
            at(s)
        )
    } else {
        format!(
            "Sent to {}, and nothing said the port is shut. It never answers, so check your next QSO shows up in the program.",
            at(s)
        )
    })
}

/// A QSO for a program that may read it any way: ASCII (a length in bytes and in characters then agree) and on one
/// line, only what's fit to leave here.
fn plain(f: &Fields) -> Fields {
    services::upload_fields(f).into_iter().map(|(k, v)| (k, ascii(&v))).filter(|(_, v)| !v.is_empty()).collect()
}

fn plain_record(f: &Fields) -> String {
    adif::write_record(&plain(f))
}

fn ascii(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for c in v.chars() {
        match c {
            ' '..='~' => out.push(c),
            c if c.is_control() => out.push(' '),
            'À'..='Å' => out.push('A'),
            'à'..='å' => out.push('a'),
            'Æ' => out.push_str("AE"),
            'æ' => out.push_str("ae"),
            'Ç' => out.push('C'),
            'ç' => out.push('c'),
            'È'..='Ë' => out.push('E'),
            'è'..='ë' => out.push('e'),
            'Ì'..='Ï' => out.push('I'),
            'ì'..='ï' => out.push('i'),
            'Ñ' => out.push('N'),
            'ñ' => out.push('n'),
            'Ò'..='Ö' | 'Ø' => out.push('O'),
            'ò'..='ö' | 'ø' => out.push('o'),
            'Ù'..='Ü' => out.push('U'),
            'ù'..='ü' => out.push('u'),
            'ß' => out.push_str("ss"),
            _ => out.push('?'),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn adif_tcp_send(s: &Service, f: &Fields) -> Went {
    let mut c = match tcp(s) {
        Ok(c) => c,
        Err(m) => return down(m),
    };
    if let Err(w) = write(&mut c, format!("{}\r\n", plain_record(f)).as_bytes()) {
        return w;
    }
    let _ = c.shutdown(std::net::Shutdown::Write);
    if linger(&mut c, WAIT / 5) { sent() } else { was(Outcome::Unsure(CUT.into())) }
}

// N1MM+'s broadcast

fn xml(v: &str) -> String {
    let v: String = v.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    v.trim().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// 32 hex digits that are this QSO's alone, the same each time it's sent.
fn id_of(j: &Job) -> String {
    let t = format!("hl2trx {} {}", j.qso.unwrap_or(0), upload::key(&j.fields));
    crate::fetch::hex(<sha2::Sha256 as sha2::Digest>::digest(t.as_bytes()))[..32].to_string()
}

/// A band as N1MM+ says it: its first MHz, near enough ("3.5", "14").
fn n1mm_band(band: &str) -> &'static str {
    match band {
        "160m" => "1.8",
        "80m" => "3.5",
        "60m" => "5",
        "40m" => "7",
        "30m" => "10",
        "20m" => "14",
        "17m" => "18",
        "15m" => "21",
        "12m" => "24",
        "10m" => "28",
        "6m" => "50",
        "4m" => "70",
        "2m" => "144",
        "1.25m" => "222",
        "70cm" => "420",
        "33cm" => "902",
        "23cm" => "1240",
        _ => "",
    }
}

/// A QSO as N1MM+ broadcasts one it has logged: its elements, in its order; what there's nothing for as it has it.
fn n1mm_contact(f: &Fields, id: &str) -> String {
    let g = |k: &str| f.get(k).map(|v| v.trim()).unwrap_or("").to_string();
    let q = adif::qso(f).ok();
    let (band, hz, start) = q.as_ref().map_or((String::new(), 0.0, 0), |q| (q.band.clone(), q.freq_hz, q.start_ms));
    let (d, t) = adif::date_time(start);
    let stamp = format!("{}-{}-{} {}:{}:{}", &d[..4], &d[4..6], &d[6..], &t[..2], &t[2..4], &t[4..]);
    let ten = |hz: f64| format!("{}", (hz / 10.0).round() as i64);
    let rx = g("FREQ_RX").parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0).map_or(hz, |m| m * 1e6);
    let mode = match adif::mode_shown(f).as_str() {
        // (which sideband: as the band has it)
        "SSB" if hz < 10e6 && band != "60m" => "LSB".to_string(),
        "SSB" => "USB".to_string(),
        m => m.to_string(),
    };
    let or = |a: String, b: &str| if a.is_empty() { b.to_string() } else { a };
    let call = g("CALL").to_ascii_uppercase();
    let mycall = g("STATION_CALLSIGN").to_ascii_uppercase();
    let e = [
        ("app", "hl2trx".into()),
        ("contestname", or(g("CONTEST_ID"), "DX")),
        ("contestnr", "0".into()),
        ("timestamp", stamp.clone()),
        ("mycall", mycall.clone()),
        ("band", n1mm_band(&band).into()),
        ("rxfreq", ten(rx)),
        ("txfreq", ten(hz)),
        ("operator", g("OPERATOR")),
        ("mode", mode),
        ("call", call.clone()),
        ("countryprefix", String::new()),
        ("wpxprefix", g("PFX")),
        ("stationprefix", mycall),
        ("continent", g("CONT")),
        ("snt", g("RST_SENT")),
        ("sntnr", or(g("STX"), "0")),
        ("rcv", g("RST_RCVD")),
        ("rcvnr", or(g("SRX"), "0")),
        ("gridsquare", g("GRIDSQUARE")),
        ("exchange1", g("SRX_STRING")),
        ("section", g("ARRL_SECT")),
        ("comment", g("COMMENT")),
        ("qth", g("QTH")),
        ("name", g("NAME")),
        ("power", g("RX_PWR")),
        ("misctext", String::new()),
        ("zone", or(g("CQZ"), "0")),
        ("prec", g("PRECEDENCE")),
        ("ck", or(g("CHECK"), "0")),
        ("ismultiplier1", "0".into()),
        ("ismultiplier2", "0".into()),
        ("ismultiplier3", "0".into()),
        ("points", "0".into()),
        ("radionr", "1".into()),
        ("run1run2", "1".into()),
        ("RoverLocation", String::new()),
        ("RadioInterfaced", "1".into()),
        ("NetworkedCompNr", "0".into()),
        ("IsOriginal", "True".into()),
        ("NetBiosName", String::new()),
        ("IsRunQSO", "0".into()),
        ("StationName", "hl2trx".into()),
        ("ID", id.into()),
        ("IsClaimedQso", "1".into()),
        ("oldtimestamp", stamp),
        ("oldcall", call),
        ("SentExchange", g("STX_STRING")),
    ];
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<contactinfo>\r\n");
    for (k, v) in e {
        out.push_str(&format!("\t<{k}>{}</{k}>\r\n", xml(&v)));
    }
    out.push_str("</contactinfo>\r\n");
    out
}

/// What N1MM+ says of itself now and then: nothing to log in it.
fn n1mm_hello(call: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<AppInfo>\r\n\t<app>hl2trx</app>\r\n\t<dbname></dbname>\r\n\t<contestnr>0</contestnr>\r\n\t<contestname>DX</contestname>\r\n\t<StationName>hl2trx</StationName>\r\n\t<mycall>{}</mycall>\r\n</AppInfo>\r\n",
        xml(call)
    )
}

// N3FJP

struct Program {
    program: String,
    version: String,
}

fn between<'a>(t: &'a str, tag: &str) -> &'a str {
    let (a, b) = (format!("<{tag}>"), format!("</{tag}>"));
    t.split_once(a.as_str()).and_then(|(_, r)| r.split_once(b.as_str())).map_or("", |(v, _)| v.trim())
}

/// Connected to an N3FJP program, which said what it is, so it's known to be one that takes an ADIF record before
/// any QSO is sent.
fn n3fjp_open(s: &Service) -> Result<(TcpStream, Program), Went> {
    let mut c = tcp(s).map_err(down)?;
    let deaf = || down(format!("something answers on {}, but not as an N3FJP program does: is that its port?", at(s)));
    c.write_all(b"<CMD><PROGRAM></CMD>\r\n").map_err(|_| deaf())?;
    let end = Instant::now() + WAIT;
    let (mut got, mut b) = (Vec::new(), [0u8; 4096]);
    // (it may be telling of other things too: each its own command)
    let reply = loop {
        let text = String::from_utf8_lossy(&got).into_owned();
        if let Some((_, r)) = text.split_once("<PROGRAMRESPONSE>")
            && let Some((r, _)) = r.split_once("</CMD>")
        {
            break r.to_string();
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() || got.len() > 64 << 10 || c.set_read_timeout(Some(left)).is_err() {
            return Err(deaf());
        }
        match c.read(&mut b) {
            Ok(n) if n > 0 => got.extend_from_slice(&b[..n]),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            _ => return Err(deaf()),
        }
    };
    let p = Program { program: brief(between(&reply, "PGM")), version: brief(between(&reply, "VER")) };
    let api: f64 = between(&reply, "APIVER").split('.').take(2).collect::<Vec<_>>().join(".").parse().unwrap_or(0.0);
    if api < 2.0 {
        return Err(was(Outcome::Hold(format!(
            "{} {} is too old to be sent QSOs (it needs one of May 2022 or later): update it",
            p.program, p.version
        ))));
    }
    Ok((c, p))
}

fn n3fjp_send(s: &Service, f: &Fields) -> Went {
    let (mut c, _) = match n3fjp_open(s) {
        Ok(v) => v,
        Err(w) => return w,
    };
    // (inside its own tags: nothing in the QSO may look like the end of them)
    let f: Fields = plain(f).into_iter().map(|(k, v)| (k, v.replace('<', "("))).collect();
    let say = format!("<CMD><ADDADIFRECORD><VALUE>{}</VALUE></CMD>\r\n", adif::write_record(&f));
    if let Err(w) = write(&mut c, say.as_bytes()) {
        return w;
    }
    if !linger(&mut c, WAIT / 5) {
        return was(Outcome::Unsure(CUT.into()));
    }
    // (an empty line: goodbye)
    let _ = c.write_all(b"\r\n");
    sent()
}

// DXKeeper

fn directive(command: &str, parameters: &str) -> String {
    format!("<command:{}>{command}<parameters:{}>{parameters}", command.len(), parameters.len())
}

/// A QSO as DXKeeper is told to log it: what's missing filled in by it, nothing uploaded anywhere for it.
fn dxkeeper_log(f: &Fields) -> String {
    let rec = plain_record(f);
    directive(
        "externallog",
        &format!("<ExternalLogADIF:{}>{rec}<DeduceMissing:1>Y<QueryCallbook:1>Y<CheckOverrides:1>Y", rec.len()),
    )
}

/// One directive, on its connection (never opened without one: DXKeeper would wait on it, its port shut to all).
fn dxkeeper_say(s: &Service, text: &str) -> Went {
    let mut c = match tcp(s) {
        Ok(c) => c,
        Err(m) => return down(m),
    };
    if let Err(w) = write(&mut c, text.as_bytes()) {
        return w;
    }
    // (it closes the connection itself once it's done with it, properly or not)
    linger(&mut c, WAIT);
    sent()
}

fn dxkeeper_send(s: &Service, f: &Fields) -> Went {
    dxkeeper_say(s, &dxkeeper_log(f))
}

fn dxkeeper_test(s: &Service, call: &str) -> Result<String, String> {
    let call = if call.is_empty() { "TEST" } else { call };
    match dxkeeper_say(s, &directive("check", call)).o {
        Outcome::Sent(_) => Ok(format!(
            "Reached {}. DXKeeper never answers, so it was asked to show your QSOs with {call}: if its log display now does, it's working.",
            at(s)
        )),
        o => Err(said(&o)),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Cloudlog and Wavelog

/// Where one is, from whatever of its address was typed: up to its index.php, with the scheme it likely has.
fn base_url(v: &str) -> Result<String, String> {
    let bad = || "its address as in the browser: https://log.example.org".to_string();
    let v = v.trim();
    let (scheme, rest) = match v.split_once("://") {
        Some((s, r)) if s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https") => {
            (s.to_ascii_lowercase(), r)
        }
        Some(_) => return Err(bad()),
        None => {
            let h = v.split(['/', ':']).next().unwrap_or("");
            let near = !h.contains('.') || h.ends_with(".local") || h.parse::<std::net::Ipv4Addr>().is_ok();
            (if near { "http" } else { "https" }.to_string(), v)
        }
    };
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let rest = rest.split("/index.php").next().unwrap_or("").trim_end_matches('/');
    let host = rest.split('/').next().unwrap_or("");
    if host.is_empty() || rest.contains('@') || rest.contains(char::is_whitespace) {
        return Err(bad());
    }
    Ok(format!("{scheme}://{rest}"))
}

fn path_part(v: &str) -> String {
    v.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// Its JSON, whatever a PHP warning put before it.
fn json_in(body: &str) -> Option<Value> {
    serde_json::from_str(body.trim()).ok().or_else(|| {
        let (a, b) = (body.find('{')?, body.rfind('}')?);
        serde_json::from_str(body.get(a..=b)?).ok()
    })
}

/// An answer that isn't its API's: what's likely wrong.
fn not_there(who: &str, a: &Answer) -> Option<String> {
    match a.status {
        300..=399 => Some(format!(
            "{who} isn't at that address any more (it sends us elsewhere): use the address the browser ends up at, with https:// if it has it"
        )),
        404 | 405 => {
            Some(format!("there's no {who} at that address: use the one its dashboard is at, up to /index.php"))
        }
        _ => None,
    }
}

fn cloudlog_send(s: &Service, f: &Fields) -> Went {
    let who = name(&s.service);
    if let Some(m) = missing(&s.service, s) {
        return was(Outcome::Hold(m.into()));
    }
    let base = match base_url(&s.text("url")) {
        Ok(b) => b,
        Err(m) => return was(Outcome::Hold(m)),
    };
    let body = json!({
        "key": s.text("api_key"), "station_profile_id": s.text("station_id"), "type": "adif",
        "string": adif::write_record(&services::upload_fields(f)),
    });
    match services::post_json(who, &format!("{base}/index.php/api/qso"), &body) {
        Ok(a) => was(cloudlog_answer(who, &a)),
        Err(m) => down(m),
    }
}

/// What came of a QSO sent: a duplicate is there already, which is all that's wanted (it may be our own, its first
/// answer lost).
fn cloudlog_answer(who: &str, a: &Answer) -> Outcome {
    if let Some(m) = not_there(who, a) {
        return Outcome::Hold(m);
    }
    let v = json_in(&a.body).unwrap_or(Value::Null);
    let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let messages = brief(
        &v.get("messages")
            .and_then(Value::as_array)
            .map(|m| m.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "))
            .unwrap_or_default(),
    );
    let reason = brief(&text("reason"));
    match (a.status, text("status").as_str()) {
        (429, _) | (500..=599, _) => Outcome::Retry(format!("{who} is busy or down ({})", a.status)),
        (_, "created" | "abort") => {
            let n = |k: &str| v.get(k).and_then(Value::as_i64);
            let logged =
                text("status") == "created" && n("imported_count") != Some(0) && n("adif_errors").unwrap_or(0) == 0;
            if logged {
                Outcome::Sent(Map::new())
            } else if messages.to_ascii_lowercase().contains("duplicate") {
                Outcome::Sent(Map::from_iter([("there".to_string(), json!(true))]))
            } else {
                Outcome::Reject(if messages.is_empty() {
                    format!("{who} didn't log it, and didn't say why")
                } else {
                    messages
                })
            }
        }
        (401 | 403, _) | (_, "failed") => {
            let r = reason.to_ascii_lowercase();
            if r.contains("callsign") || r.contains("call is empty") || r.contains("json") {
                Outcome::Reject(format!("{who}: {reason}"))
            } else if r.contains("station id") {
                Outcome::Hold(format!(
                    "{who} says that station location isn't this key's: press Test to choose from yours"
                ))
            } else if r.contains("write") {
                Outcome::Hold(format!("{who}'s API key can only read: make one that can write too"))
            } else {
                Outcome::Hold(format!("{who} refused the API key"))
            }
        }
        _ => Outcome::Retry(format!("{who} answered, but not as its API does ({}): {}", a.status, brief(&a.body))),
    }
}

fn cloudlog_test(s: &Service, call: &str) -> (Result<String, String>, Vec<Location>) {
    let who = name(&s.service);
    let key = path_part(&s.text("api_key"));
    let ask = || -> Result<Vec<Location>, String> {
        if s.text("url").is_empty() {
            return Err("its address is needed (https://log.example.org)".into());
        }
        let base = base_url(&s.text("url"))?;
        if key.is_empty() {
            return Err("its API key is needed".into());
        }
        let refused = || format!("Reached {who}, but it refused the API key.");
        let a = services::get_plain(who, &format!("{base}/index.php/api/station_info/{key}"))?;
        if let Some(m) = not_there(who, &a) {
            return Err(m);
        }
        if a.status == 401 || a.status == 403 {
            return Err(refused());
        }
        let Some(list) = serde_json::from_str::<Value>(a.body.trim()).ok().and_then(|v| v.as_array().cloned()) else {
            return Err(format!("something answers there, but not as {who} does ({})", a.status));
        };
        let auth = services::get_plain(who, &format!("{base}/index.php/api/auth/{key}"))?;
        if auth.body.to_ascii_lowercase().contains("<rights>r</rights>") {
            return Err(format!("Reached {who}, but that API key can only read: make one that can write too."));
        }
        let t = |v: &Value, k: &str| match v.get(k) {
            Some(Value::String(s)) => brief(s),
            Some(Value::Number(n)) => n.to_string(),
            _ => String::new(),
        };
        Ok(list
            .iter()
            .map(|v| Location {
                id: t(v, "station_id"),
                name: t(v, "station_profile_name"),
                call: t(v, "station_callsign"),
            })
            .filter(|l| !l.id.is_empty())
            .collect())
    };
    let l = match ask() {
        Ok(l) => l,
        Err(m) => return (Err(m), vec![]),
    };
    let id = s.text("station_id");
    let r = if l.is_empty() {
        Err(format!("Reached {who}, but it has no station location yet: make one there first."))
    } else if id.is_empty() {
        Ok(format!("Reached {who}: now choose the station location."))
    } else {
        match l.iter().find(|x| x.id == id) {
            None => Err(format!("Reached {who}, but it has no station location {id}: choose one of yours.")),
            Some(x) if !call.is_empty() && !x.call.is_empty() && !x.call.eq_ignore_ascii_case(call) => {
                Err(format!("Reached {who}, but {} is {}'s location: it takes no QSO made as {call}.", x.name, x.call))
            }
            Some(x) => Ok(format!("Reached {who}: QSOs will go to {} ({}).", x.name, x.call)),
        }
    };
    (r, l)
}

// ---------------------------------------------------------------------------------------------------------------
// HRDLog.net

fn hrdlog_send(url: &str, s: &Service, f: &Fields) -> Went {
    if let Some(m) = missing("hrdlog", s) {
        return was(Outcome::Hold(m.into()));
    }
    let rec = adif::write_record(&services::upload_fields(f));
    let form = [("Callsign", s.callsign()), ("Code", s.text("code")), ("App", "hl2trx".into()), ("ADIFData", rec)];
    let form: Vec<(&str, &str)> = form.iter().map(|(k, v)| (*k, v.as_str())).collect();
    match services::post_form("HRDLog.net", url, &form) {
        Ok(a) => was(hrdlog_answer(&a)),
        Err(m) => down(m),
    }
}

fn hrdlog_answer(a: &Answer) -> Outcome {
    let b = a.body.to_ascii_lowercase();
    let error = b.find("<error>").map(|i| {
        let t = &a.body[i + 7..];
        brief(t.split("</").next().unwrap_or(t))
    });
    if let Some(e) = error {
        let l = e.to_ascii_lowercase();
        return if l.contains("unknown user") {
            Outcome::Hold("HRDLog.net doesn't know that callsign: is it registered there?".into())
        } else if l.contains("invalid token") {
            Outcome::Hold("HRDLog.net refused the upload code".into())
        } else {
            Outcome::Reject(format!("HRDLog.net: {e}"))
        };
    }
    if b.contains("<insert>1") {
        Outcome::Sent(Map::new())
    } else if b.contains("<insert>0") {
        Outcome::Sent(Map::from_iter([("there".to_string(), json!(true))]))
    } else {
        Outcome::Retry(format!("HRDLog.net gave no answer that could be read ({})", a.status))
    }
}

fn hrdlog_test(url: &str, s: &Service) -> Result<String, String> {
    if let Some(m) = missing("hrdlog", s) {
        return Err(m.into());
    }
    let a = services::get_plain("HRDLog.net", url)?;
    if a.status >= 500 {
        return Err(format!("HRDLog.net is down ({})", a.status));
    }
    Ok("Reached HRDLog.net. It checks the callsign and code only when a QSO comes, so watch the first one.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use station::logbook::Logbook;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    fn f(p: &[(&str, &str)]) -> Fields {
        p.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn qso(call: &str) -> Fields {
        f(&[
            ("CALL", call),
            ("QSO_DATE", "20261224"),
            ("TIME_ON", "120304"),
            ("BAND", "20m"),
            ("FREQ", "14.0251"),
            ("MODE", "CW"),
            ("RST_SENT", "599"),
            ("RST_RCVD", "579"),
            ("STATION_CALLSIGN", "M9PSY"),
        ])
    }

    const REC: &str = "<CALL:5>G4ABC <QSO_DATE:8>20261224 <TIME_ON:6>120304 <BAND:3>20m <FREQ:7>14.0251 <MODE:2>CW <RST_SENT:3>599 <RST_RCVD:3>579 <STATION_CALLSIGN:5>M9PSY <EOR>";

    fn service(name: &str, config: Value) -> Service {
        Service {
            book: 1,
            service: name.into(),
            config: json!({ "enabled": true, "delay_s": 0 }).as_object().unwrap().clone(),
            account: Some(upload::Account {
                service: name.into(),
                callsign: "M9PSY".into(),
                config: config.as_object().unwrap().clone(),
                ..Default::default()
            }),
        }
    }

    /// What one connection does with what it's sent.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Does {
        /// Reads it all, answers nothing, closes when we do.
        Reads,
        /// Reads a directive, then closes, as DXKeeper does.
        ReadsAndCloses,
        /// Never reads, never answers.
        Hangs,
        /// Cuts it off with most of it unread.
        Drops,
        /// Answers what makes no sense.
        Rubbish,
        /// An N3FJP program of this API version.
        N3fjp(&'static str),
        /// One that says what it is, then cuts the QSO off.
        N3fjpDrops,
    }

    /// A program listening: what each connection sent it, whole ones only as far as it read.
    struct Fake {
        port: u16,
        got: Arc<Mutex<Vec<String>>>,
    }

    impl Fake {
        fn new(does: Vec<Does>) -> Fake {
            Fake::on(TcpListener::bind("127.0.0.1:0").unwrap(), does)
        }

        fn on(l: TcpListener, does: Vec<Does>) -> Fake {
            let port = l.local_addr().unwrap().port();
            let got = Arc::new(Mutex::new(Vec::new()));
            let g = got.clone();
            std::thread::spawn(move || {
                let mut held = Vec::new();
                for (i, d) in does.into_iter().enumerate() {
                    let (mut s, _) = l.accept().unwrap();
                    g.lock().unwrap().push(String::new());
                    let _ = s.set_read_timeout(Some(Duration::from_millis(1500)));
                    let keep = |b: &[u8]| g.lock().unwrap()[i].push_str(&String::from_utf8_lossy(b));
                    let mut b = [0u8; 4096];
                    let hello = |s: &mut TcpStream, api: &str| {
                        let mut line = String::new();
                        while !line.ends_with("\r\n") {
                            let mut one = [0u8; 1];
                            s.read_exact(&mut one).unwrap();
                            line.push(one[0] as char);
                        }
                        assert_eq!(line, "<CMD><PROGRAM></CMD>\r\n");
                        // (another command of its own first, and the answer in two pieces)
                        s.write_all(b"<CMD><CALLTABEVENT><CALL>LA9A</CALL></CMD>\r\n<CMD><PROGRAMRES").unwrap();
                        std::thread::sleep(Duration::from_millis(20));
                        write!(
                            s,
                            "PONSE><PGM>N3FJP's Amateur Contact Log</PGM><VER>7.0</VER><APIVER>{api}</APIVER></CMD>\r\n"
                        )
                        .unwrap();
                    };
                    match d {
                        Does::Reads | Does::ReadsAndCloses => loop {
                            match s.read(&mut b) {
                                Ok(n) if n > 0 => {
                                    keep(&b[..n]);
                                    if d == Does::ReadsAndCloses {
                                        break;
                                    }
                                }
                                _ => break,
                            }
                        },
                        Does::Hangs => held.push(s),
                        Does::Drops => {
                            s.read_exact(&mut b[..5]).unwrap();
                        }
                        Does::Rubbish => {
                            s.write_all(b"\0\xff<<<HTTP/1.1 500 what?</CMD></PROGRAMRESPONSE>\r\n\r\n").unwrap();
                            while let Ok(n) = s.read(&mut b)
                                && n > 0
                            {
                                keep(&b[..n]);
                            }
                        }
                        Does::N3fjp(api) => {
                            hello(&mut s, api);
                            while let Ok(n) = s.read(&mut b)
                                && n > 0
                            {
                                keep(&b[..n]);
                            }
                        }
                        Does::N3fjpDrops => {
                            hello(&mut s, "2.2");
                            s.read_exact(&mut b[..5]).unwrap();
                        }
                    }
                }
                // (those left hanging stay so)
                if !held.is_empty() {
                    std::thread::sleep(Duration::from_secs(120));
                }
            });
            Fake { port, got }
        }

        fn got(&self) -> Vec<String> {
            // (its thread may still be reading the last of it)
            std::thread::sleep(Duration::from_millis(60));
            self.got.lock().unwrap().clone()
        }
    }

    fn shut_port() -> u16 {
        TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    /// The account's port for a program really listening on `port`.
    fn typed(name: &str, port: u16) -> String {
        if name == "dxkeeper" { port - 1 } else { port }.to_string()
    }

    fn local(name: &str, port: u16) -> Service {
        service(name, json!({ "host": "127.0.0.1", "port": typed(name, port), "proto": "tcp" }))
    }

    fn job(fields: Fields) -> Job {
        Job { id: 1, book: 1, qso: Some(7), kind: "send".into(), fields, ..Default::default() }
    }

    fn kind(w: &Went) -> &'static str {
        match (&w.o, w.down) {
            (Outcome::Sent(_), false) => "sent",
            (Outcome::Retry(_), true) => "down",
            (Outcome::Retry(_), false) => "retry",
            (Outcome::Reject(_), false) => "reject",
            (Outcome::Hold(_), false) => "hold",
            (Outcome::Unsure(_), false) => "unsure",
            _ => "wrong",
        }
    }

    #[test]
    fn each_program_is_sent_what_it_reads() {
        let j = job(qso("G4ABC"));
        let fake = Fake::new(vec![Does::Reads]);
        assert_eq!(kind(&send(&local("adif", fake.port), &j)), "sent");
        assert_eq!(fake.got(), [format!("{REC}\r\n")]);

        let fake = Fake::new(vec![Does::ReadsAndCloses]);
        assert_eq!(kind(&send(&local("dxkeeper", fake.port), &j)), "sent");
        assert_eq!(
            fake.got(),
            [format!(
                "<command:11>externallog<parameters:{}><ExternalLogADIF:{}>{REC}<DeduceMissing:1>Y<QueryCallbook:1>Y<CheckOverrides:1>Y",
                REC.len()
                    + "<ExternalLogADIF:159>".len()
                    + "<DeduceMissing:1>Y<QueryCallbook:1>Y<CheckOverrides:1>Y".len(),
                REC.len()
            )]
        );

        let fake = Fake::new(vec![Does::N3fjp("2.0")]);
        assert_eq!(kind(&send(&local("n3fjp", fake.port), &j)), "sent");
        assert_eq!(fake.got(), [format!("<CMD><ADDADIFRECORD><VALUE>{REC}</VALUE></CMD>\r\n\r\n")]);
    }

    /// The published examples, byte for byte: their parameters' count covers everything after it.
    #[test]
    fn dxkeepers_own_examples() {
        assert_eq!(directive("check", "vk9ns"), "<command:5>check<parameters:5>vk9ns");
        let d = dxkeeper_log(&f(&[("CALL", "P5DX"), ("COMMENT", "Tänk <EOR> på")]));
        let (_, rest) = d.split_once("<parameters:").unwrap();
        let (n, params) = rest.split_once('>').unwrap();
        assert_eq!(n.parse::<usize>().unwrap(), params.len());
        let (n, inner) = params.strip_prefix("<ExternalLogADIF:").unwrap().split_once('>').unwrap();
        let rec = &inner[..n.parse::<usize>().unwrap()];
        assert!(rec.ends_with("<EOR>") && d.is_ascii(), "{d}");
        assert_eq!(adif::read_adi(rec).1, [f(&[("CALL", "P5DX"), ("COMMENT", "Tank <EOR> pa")])]);
        assert!(!d.to_ascii_lowercase().contains("upload"), "it's asked to upload nothing");
    }

    #[test]
    fn how_far_a_try_got_decides_what_becomes_of_the_qso() {
        let j = job(qso("G4ABC"));
        // (does, ADIF over TCP, DXKeeper)
        for (d, a, x) in [
            (Does::Reads, "sent", "sent"),
            (Does::Rubbish, "sent", "sent"),
            // (it has it, as far as can be known: it never answers anyway)
            (Does::Hangs, "sent", "sent"),
            (Does::Drops, "unsure", "sent"),
        ] {
            for (name, want) in [("adif", a), ("dxkeeper", x)] {
                let fake = Fake::new(vec![d]);
                let w = send(&local(name, fake.port), &j);
                assert_eq!(kind(&w), want, "{name} {d:?} {:?}", w.o);
            }
        }
        for name in ["adif", "dxkeeper", "n3fjp"] {
            let w = send(&local(name, shut_port()), &j);
            assert_eq!(kind(&w), "down", "{name}");
            assert!(said(&w.o).starts_with("nothing is listening on 127.0.0.1 port "), "{:?}", w.o);
        }
        // N3FJP: no QSO goes to what isn't known to be one
        for (d, want) in [
            (Does::Hangs, "down"),
            (Does::Drops, "down"),
            (Does::Rubbish, "down"),
            (Does::N3fjp("1.9"), "hold"),
            (Does::N3fjpDrops, "unsure"),
        ] {
            let fake = Fake::new(vec![d]);
            let w = send(&local("n3fjp", fake.port), &j);
            assert_eq!(kind(&w), want, "{d:?} {:?}", w.o);
            assert!(fake.got().iter().all(|g| !g.contains("ADDADIFRECORD")), "{d:?}");
        }
        // stuck half-way: more than the connection holds, and never read
        let mut big = qso("G4ABC");
        big.insert("COMMENT".into(), "x".repeat(16 << 20));
        let fake = Fake::new(vec![Does::Hangs]);
        assert_eq!(kind(&send(&local("adif", fake.port), &job(big))), "unsure");
        // no such computer
        let s = service("adif", json!({ "host": "no-such-host.invalid", "port": "1", "proto": "tcp" }));
        let w = send(&s, &j);
        assert!(kind(&w) == "down" && said(&w.o).contains("no computer called no-such-host.invalid"), "{:?}", w.o);
    }

    #[test]
    fn datagrams_and_a_port_with_no_one_on_it() {
        let j = job(qso("G4ABC"));
        let u = UdpSocket::bind("127.0.0.1:0").unwrap();
        u.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let port = u.local_addr().unwrap().port().to_string();
        let to = |name: &str, port: &str| service(name, json!({ "host": "127.0.0.1", "port": port, "proto": "udp" }));
        let mut b = [0u8; 65536];
        assert_eq!(kind(&send(&to("adif", &port), &j)), "sent");
        let n = u.recv(&mut b).unwrap();
        assert_eq!(std::str::from_utf8(&b[..n]).unwrap(), REC);
        assert_eq!(kind(&send(&to("n1mm", &port), &j)), "sent");
        let n = u.recv(&mut b).unwrap();
        assert!(
            b[..n].starts_with(b"<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<contactinfo>\r\n\t<app>hl2trx</app>")
        );
        // the tests log nothing
        let (r, _) = test(&to("n1mm", &port), "M9PSY");
        assert!(r.unwrap().starts_with("Reached: a program is listening on 127.0.0.1 port "));
        let n = u.recv(&mut b).unwrap();
        let t = String::from_utf8_lossy(&b[..n]).into_owned();
        assert!(t.contains("<AppInfo>") && !t.contains("contactinfo"), "{t}");
        test(&to("adif", &port), "M9PSY").0.unwrap();
        let n = u.recv(&mut b).unwrap();
        assert!(adif::read_adi(&String::from_utf8_lossy(&b[..n])).1.is_empty());
        drop(u);
        for name in ["n1mm", "adif"] {
            let w = send(&to(name, &port), &j);
            assert_eq!(kind(&w), "down", "{name} {:?}", w.o);
            assert!(test(&to(name, &port), "").0.unwrap_err().starts_with("nothing is listening on 127.0.0.1 port "));
        }
        // more than a datagram holds: not sent, and said
        let mut big = qso("G4ABC");
        big.insert("COMMENT".into(), "x".repeat(70_000));
        assert_ne!(kind(&send(&to("adif", &port), &job(big))), "sent");
    }

    #[test]
    fn a_contact_as_n1mm_broadcasts_one() {
        let mut q = qso("g4abc");
        for (k, v) in [
            ("STX", "5"),
            ("SRX", "17"),
            ("SRX_STRING", "NY & <3>"),
            ("GRIDSQUARE", "IO91"),
            ("CONTEST_ID", "CWOPS"),
            ("CQZ", "14"),
        ] {
            q.insert(k.into(), v.into());
        }
        let t = n1mm_contact(&q, "f9ffac4fcd3e479ca86e137df1338531");
        for want in [
            "<contestname>CWOPS</contestname>",
            "<timestamp>2026-12-24 12:03:04</timestamp>",
            "<mycall>M9PSY</mycall>",
            "<band>14</band>",
            "<rxfreq>1402510</rxfreq>",
            "<txfreq>1402510</txfreq>",
            "<mode>CW</mode>",
            "<call>G4ABC</call>",
            "<snt>599</snt>",
            "<sntnr>5</sntnr>",
            "<rcv>579</rcv>",
            "<rcvnr>17</rcvnr>",
            "<gridsquare>IO91</gridsquare>",
            "<exchange1>NY &amp; &lt;3&gt;</exchange1>",
            "<zone>14</zone>",
            "<ID>f9ffac4fcd3e479ca86e137df1338531</ID>",
            "<oldcall>G4ABC</oldcall>",
        ] {
            assert!(t.contains(want), "{want}\n{t}");
        }
        // the published element order
        let at = |k: &str| t.find(&format!("<{k}>")).unwrap_or_else(|| panic!("{k}"));
        let order = [
            "app",
            "contestname",
            "contestnr",
            "timestamp",
            "mycall",
            "band",
            "rxfreq",
            "txfreq",
            "operator",
            "mode",
            "call",
            "countryprefix",
            "wpxprefix",
            "stationprefix",
            "continent",
            "snt",
            "sntnr",
            "rcv",
            "rcvnr",
            "gridsquare",
            "exchange1",
            "section",
            "comment",
            "qth",
            "name",
            "power",
            "misctext",
            "zone",
            "prec",
            "ck",
            "ismultiplier1",
            "ismultiplier2",
            "ismultiplier3",
            "points",
            "radionr",
            "run1run2",
            "RoverLocation",
            "RadioInterfaced",
            "NetworkedCompNr",
            "IsOriginal",
            "NetBiosName",
            "IsRunQSO",
            "StationName",
            "ID",
            "IsClaimedQso",
            "oldtimestamp",
            "oldcall",
            "SentExchange",
        ];
        assert!(order.windows(2).all(|w| at(w[0]) < at(w[1])));
        let with = |p: &[(&str, &str)]| {
            let mut q = qso("G4ABC");
            q.extend(f(p));
            n1mm_contact(&q, "x")
        };
        assert!(with(&[("MODE", "SSB"), ("BAND", "40m"), ("FREQ", "7.15")]).contains("<mode>LSB</mode>"));
        assert!(with(&[("MODE", "SSB")]).contains("<mode>USB</mode>"));
        assert!(with(&[("MODE", "SSB"), ("BAND", "60m"), ("FREQ", "5.4")]).contains("<mode>USB</mode>"));
        assert!(with(&[("MODE", "MFSK"), ("SUBMODE", "FT4")]).contains("<mode>FT4</mode>"));
        assert!(
            with(&[("BAND", "80m"), ("FREQ", "3.52519")]).contains("<band>3.5</band>\r\n\t<rxfreq>352519</rxfreq>")
        );
        // nothing there at all: still well made
        assert!(n1mm_contact(&Fields::new(), "x").contains("<contestname>DX</contestname>"));
        let (a, b) = (job(qso("G4ABC")), job(qso("G4ABD")));
        assert!(id_of(&a).len() == 32 && id_of(&a) == id_of(&a.clone()) && id_of(&a) != id_of(&b));
    }

    #[test]
    fn nothing_in_a_qso_gets_out_of_its_place() {
        let mut q = qso("G4ABC");
        q.insert("COMMENT".into(), "a\r\n</VALUE></CMD>\r\n<CMD><CLOSE></CMD>".into());
        q.insert("NOTES".into(), "private".into());
        q.insert("NAME".into(), "José Łukasz 日本".into());
        let fake = Fake::new(vec![Does::N3fjp("2.2")]);
        assert_eq!(kind(&send(&local("n3fjp", fake.port), &job(q.clone()))), "sent");
        let got = fake.got().remove(0);
        assert_eq!(got.matches("</VALUE></CMD>").count(), 1, "{got}");
        assert_eq!(got.trim_end().lines().count(), 1, "one line, so one command: {got}");
        assert!(got.contains("<NAME:14>Jose ?ukasz ??") && !got.contains("private"), "{got}");
        assert!(!n1mm_contact(&q, "x").contains("private"));
        assert!(!n1mm_contact(&f(&[("COMMENT", "a</comment>\0")]), "x").contains("a</comment>\0"));
    }

    // The queue with it, over the database as the server has it.

    fn setup(name: &str, config: Value) -> (Db, i64, i64) {
        let d = Db::memory();
        let b = d
            .logbook_create(&Logbook { name: "Main".into(), station_call: "M9PSY".into(), ..Default::default() })
            .unwrap();
        let a = d.log_account_create(name, "M9PSY", "", config.as_object().unwrap()).unwrap();
        let on = json!({ "enabled": true, "delay_s": 0, "account": a });
        d.log_service_save(b, name, on.as_object().unwrap()).unwrap();
        (d, b, a)
    }

    /// All that's due, however long it was to wait.
    fn go(d: &Db, b: i64, name: &str) -> usize {
        let jobs = d.log_jobs_due(i64::MAX, 1000);
        let s = d.log_service(b, name).unwrap();
        if !jobs.is_empty() {
            pass(d, &s, &jobs, &|| false);
        }
        jobs.len()
    }

    fn records(got: &[String]) -> usize {
        got.iter().map(|g| g.matches("<EOR>").count()).sum()
    }

    /// Whatever the program does, in whatever order, no QSO reaches it whole more than once: hundreds of tries, with
    /// the settings saved and everything retried in between.
    #[test]
    fn no_qso_is_ever_sent_twice() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut rnd = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for name in ["adif", "dxkeeper", "n3fjp"] {
            for _ in 0..6 {
                let all: &[Does] = if name == "n3fjp" {
                    &[Does::N3fjp("2.2"), Does::N3fjpDrops, Does::Drops, Does::Rubbish, Does::Hangs]
                } else {
                    &[Does::Reads, Does::ReadsAndCloses, Does::Drops, Does::Rubbish]
                };
                let mut does: Vec<Does> = (0..6).map(|_| all[rnd(all.len())]).collect();
                does.extend(vec![all[0]; 20]);
                let fake = Fake::new(does.clone());
                let config = json!({ "host": "127.0.0.1", "port": typed(name, fake.port), "proto": "tcp" });
                let (d, b, a) = setup(name, config.clone());
                let calls = ["G4AAA", "G4BBB", "G4CCC", "G4DDD"];
                for c in calls {
                    d.qso_add(b, &qso(c)).unwrap();
                }
                for _ in 0..12 {
                    go(&d, b, name);
                    d.log_account_update(a, "M9PSY", "", config.as_object().unwrap()).unwrap();
                    d.log_retry(b, name, None);
                    let _ = d.log_queue_unsent(b, name);
                }
                let got = fake.got();
                for c in calls {
                    let n = got.iter().map(|g| g.matches(&format!("<CALL:5>{c}")).count()).sum::<usize>();
                    assert!(n <= 1, "{name}: {c} {n} times ({does:?}): {got:?}");
                }
                let n = d.log_counts(b, name);
                let unsure = d.log_failed(b, name).iter().filter(|f| f.unsure).count() as i64;
                assert_eq!((n.pending, n.failed, n.sent + unsure), (0, unsure, 4), "{name} {does:?}");
            }
        }
    }

    #[test]
    fn a_program_not_running_yet_gets_everything_once_when_it_is() {
        for name in ["adif", "dxkeeper", "n3fjp"] {
            let port = shut_port();
            let (d, b, _) = setup(name, json!({ "host": "127.0.0.1", "port": typed(name, port), "proto": "tcp" }));
            for c in ["G4AAA", "G4BBB", "G4CCC"] {
                d.qso_add(b, &qso(c)).unwrap();
            }
            for _ in 0..upload::GIVE_UP + 5 {
                assert_eq!(go(&d, b, name), 3, "never given up");
            }
            let s = d.log_service(b, name).unwrap();
            assert!(s.account.unwrap().last_error.starts_with("nothing is listening on 127.0.0.1"));
            let now = station::now_ms();
            assert!(d.log_jobs_due(now + LOCAL_RETRY_MS + 1000, 10).len() == 3, "and asked again within minutes");
            assert!(d.log_jobs_due(now + 1000, 10).is_empty(), "but not at once");
            assert_eq!(d.log_retry(b, name, None), 3, "unless asked");
            assert_eq!(d.log_jobs_due(now + 1000, 10).len(), 3);
            let l = TcpListener::bind(("127.0.0.1", port)).unwrap();
            let fake = Fake::on(l, vec![if name == "n3fjp" { Does::N3fjp("2.2") } else { Does::ReadsAndCloses }; 3]);
            assert_eq!(go(&d, b, name), 3);
            assert_eq!(go(&d, b, name), 0);
            let got = fake.got();
            assert_eq!((got.len(), records(&got), d.log_counts(b, name).sent), (3, 3, 3), "{name}");
            assert!(got[0].contains("G4AAA") && got[2].contains("G4CCC"), "in the order they were made");
            let s = d.log_service(b, name).unwrap();
            let a = s.account.unwrap();
            assert!(a.last_ok_ms > 0 && a.last_error.is_empty());
        }
    }

    /// The server stopped between the QSO going and that being kept: it isn't sent again.
    #[test]
    fn a_qso_going_as_the_server_stops_isnt_sent_again() {
        let fake = Fake::new(vec![Does::Reads; 2]);
        let (d, b, _) = setup("adif", json!({ "host": "127.0.0.1", "port": fake.port.to_string(), "proto": "tcp" }));
        d.qso_add(b, &qso("G4AAA")).unwrap();
        let s = d.log_service(b, "adif").unwrap();
        let j = d.log_jobs_due(i64::MAX, 1).remove(0);
        assert!(d.log_job_begin(&j));
        assert_eq!(kind(&send(&s, &j)), "sent");
        // (and here it stops)
        assert_eq!(go(&d, b, "adif"), 0);
        assert_eq!(records(&fake.got()), 1);
        assert!(d.log_failed(b, "adif")[0].unsure);
        // the operator looked, and it isn't there
        d.log_retry(b, "adif", Some(j.id));
        assert_eq!(go(&d, b, "adif"), 1);
        assert_eq!((records(&fake.got()), d.log_counts(b, "adif").sent), (2, 1));
    }

    /// A program too old: stopped, with the QSO kept to go when it's updated, and not as one that may have gone.
    #[test]
    fn a_program_too_old_stops_it_and_keeps_the_qso() {
        let fake = Fake::new(vec![Does::N3fjp("1.6"), Does::N3fjp("2.0")]);
        let config = json!({ "host": "127.0.0.1", "port": fake.port.to_string() });
        let (d, b, a) = setup("n3fjp", config.clone());
        d.qso_add(b, &qso("G4AAA")).unwrap();
        go(&d, b, "n3fjp");
        assert!(d.log_account(a).unwrap().held.contains("update it"));
        assert_eq!(go(&d, b, "n3fjp"), 0, "stopped");
        assert!(d.log_failed(b, "n3fjp").is_empty());
        d.log_retry(b, "n3fjp", None);
        assert_eq!(go(&d, b, "n3fjp"), 1);
        assert_eq!((records(&fake.got()), d.log_counts(b, "n3fjp").sent), (1, 1));
    }

    // On the web

    /// What a web server does with each request: an answer, or cut off after reading it, or silence.
    type Web = Box<dyn FnMut(&str, &str) -> Option<(u16, String)> + Send>;

    /// A server that hands each request (its first line, its body) to `f`: None cuts it off.
    fn web(mut f: Web) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            while let Ok((mut s, _)) = l.accept() {
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                let mut length = 0;
                loop {
                    let mut h = String::new();
                    if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':')
                        && k.eq_ignore_ascii_case("content-length")
                    {
                        length = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut b = vec![0; length];
                let _ = r.read_exact(&mut b);
                if let Some((status, body)) = f(line.trim(), &String::from_utf8_lossy(&b)) {
                    let to = if (300..400).contains(&status) { "Location: https://elsewhere.invalid/\r\n" } else { "" };
                    let _ = write!(
                        s,
                        "HTTP/1.1 {status} X\r\n{to}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                }
            }
        });
        url
    }

    fn cloud(url: &str) -> Value {
        json!({ "url": url, "api_key": "SECRETKEY", "station_id": "3" })
    }

    /// A Cloudlog that keeps what it's sent once, but whose first answers are lost: each QSO logged once.
    #[test]
    fn an_answer_lost_and_the_qso_found_there_already() {
        for name in ["cloudlog", "wavelog"] {
            let log = Arc::new(Mutex::new(Vec::<String>::new()));
            let (l2, mut n) = (log.clone(), 0);
            let wave = name == "wavelog";
            let url = web(Box::new(move |line, body| {
                assert_eq!(line, "POST /index.php/api/qso HTTP/1.1");
                let v: Value = serde_json::from_str(body).unwrap();
                assert_eq!(
                    (&v["key"], &v["station_profile_id"], &v["type"]),
                    (&json!("SECRETKEY"), &json!("3"), &json!("adif"))
                );
                let rec = v["string"].as_str().unwrap().to_string();
                n += 1;
                let mut l = l2.lock().unwrap();
                if l.contains(&rec) {
                    return Some(if wave {
                        (400, json!({"status":"abort","type":"adif","string":"","adif_count":1,"adif_errors":1,"messages":["","<b>Duplicate for G4AAA</b><br>"]}).to_string())
                    } else {
                        (201, json!({"status":"created","type":"adif","string":rec,"imported_count":0,"messages":["Date/Time: 2026-12-24 Callsign: G4AAA Band: 20m  Duplicate<br>"]}).to_string())
                    });
                }
                l.push(rec);
                (n > 1).then(|| {
                    (
                        201,
                        json!({"status":"created","type":"adif","string":"","imported_count":1,"messages":[]})
                            .to_string(),
                    )
                })
            }));
            let (d, b, _) = setup(name, cloud(&url));
            d.qso_add(b, &qso("G4AAA")).unwrap();
            d.qso_add(b, &qso("G4BBB")).unwrap();
            go(&d, b, name);
            assert_eq!(d.log_counts(b, name).sent, 0, "unreachable: the other wasn't tried either");
            go(&d, b, name);
            go(&d, b, name);
            assert_eq!((d.log_counts(b, name).sent, log.lock().unwrap().len()), (2, 2), "{name}");
        }
    }

    fn k(o: &Outcome) -> &'static str {
        match o {
            Outcome::Sent(_) => "sent",
            Outcome::Retry(_) => "retry",
            Outcome::Reject(_) => "reject",
            Outcome::Hold(_) => "hold",
            Outcome::Unsure(_) => "unsure",
        }
    }

    #[test]
    fn cloudlogs_answers() {
        for (status, body, want) in [
            (201, r#"{"status":"created","type":"adif","string":"x","imported_count":1,"messages":[]}"#, "sent"),
            (
                201,
                r#"{"status":"created","type":"adif","string":"","adif_count":1,"adif_errors":0,"messages":[""]}"#,
                "sent",
            ),
            (201, "<br />\nWarning: Undefined index in {main}<br />\n", "retry"),
            (201, "Deprecated: x<br>{\"status\":\"created\",\"imported_count\":1,\"messages\":[]}", "sent"),
            (201, r#"{"status":"created","imported_count":0,"messages":["Band not known<br>"]}"#, "reject"),
            (
                400,
                r#"{"status":"abort","adif_errors":1,"messages":["","Differing station callsign G4X while importing QSO SKIPPED"]}"#,
                "reject",
            ),
            (400, r#"{"status":"abort","adif_errors":1,"messages":["","Duplicate for G4ABC"]}"#, "sent"),
            (401, r#"{"status":"failed","reason":"missing api key"}"#, "hold"),
            (401, r#"{"status":"failed","reason":"missing or wrong api key"}"#, "hold"),
            (403, r#"{"status":"failed","reason":"API key does not have write permissions"}"#, "hold"),
            (401, r#"{"status":"failed","reason":"station id does not belong to the API key owner."}"#, "hold"),
            (
                401,
                r#"{"status":"failed","reason":"station callsign does not match station callsign in station profile."}"#,
                "reject",
            ),
            (200, r#"{"status":"failed","reason":"wrong JSON"}"#, "reject"),
            (404, "<html>not found</html>", "hold"),
            (301, "", "hold"),
            (429, "", "retry"),
            (502, "<html>bad gateway</html>", "retry"),
            (200, "<html>welcome</html>", "retry"),
            (200, "", "retry"),
            (201, "[]", "retry"),
            (201, "{\"status\":7,\"messages\":3}", "retry"),
        ] {
            let o = cloudlog_answer("Cloudlog", &Answer { status, body: body.into() });
            assert_eq!(k(&o), want, "{status} {body} {o:?}");
        }
    }

    #[test]
    fn cloudlog_tested_and_its_locations_offered() {
        let url = web(Box::new(|line, _| {
            let r = |s: u16, b: &str| Some((s, b.to_string()));
            match line {
                "GET /index.php/api/station_info/SECRETKEY HTTP/1.1" => r(
                    200,
                    r#"[{"station_id":"3","station_profile_name":"Home","station_gridsquare":"IO91","station_callsign":"M9PSY","station_active":"1"},{"station_id":4,"station_profile_name":"Club","station_callsign":"G9CLB"}]"#,
                ),
                "GET /index.php/api/auth/SECRETKEY HTTP/1.1" => {
                    r(200, "<auth><status>Valid</status><rights>rw</rights></auth>")
                }
                "GET /index.php/api/station_info/a%2Fb%3F HTTP/1.1" => r(200, "[]"),
                "GET /index.php/api/station_info/readonly HTTP/1.1" => r(200, "[]"),
                "GET /index.php/api/auth/readonly HTTP/1.1" => {
                    r(200, "<auth><status>Valid</status><rights>r</rights></auth>")
                }
                "GET /moved/index.php/api/station_info/SECRETKEY HTTP/1.1" => r(302, ""),
                "GET /other/index.php/api/station_info/SECRETKEY HTTP/1.1" => r(200, "<html>a router</html>"),
                l if l.contains("station_info") => r(401, r#"{"status":"failed","reason":"missing api key"}"#),
                _ => r(404, ""),
            }
        }));
        let t = |url: &str, key: &str, id: &str, call: &str| {
            test(&service("cloudlog", json!({ "url": url, "api_key": key, "station_id": id })), call)
        };
        let (r, l) = t(&url, "SECRETKEY", "", "M9PSY");
        assert_eq!(r.unwrap(), "Reached Cloudlog: now choose the station location.");
        assert_eq!(l[1], Location { id: "4".into(), name: "Club".into(), call: "G9CLB".into() });
        // (its address as copied from the browser)
        let (r, _) = t(&format!("{url}/index.php/dashboard"), "SECRETKEY", "3", "M9PSY");
        assert_eq!(r.unwrap(), "Reached Cloudlog: QSOs will go to Home (M9PSY).");
        let bad = |url: &str, key: &str, id: &str, want: &str| {
            let e = t(url, key, id, "M9PSY").0.unwrap_err();
            assert!(e.contains(want) && !e.contains("SECRETKEY"), "{e}");
        };
        bad(&url, "SECRETKEY", "4", "is G9CLB's location");
        bad(&url, "SECRETKEY", "9", "no station location 9");
        bad(&url, "wrong", "3", "refused the API key");
        bad(&url, "readonly", "3", "can only read");
        bad(&url, "a/b?", "3", "no station location yet");
        bad(&format!("{url}/moved"), "SECRETKEY", "3", "sends us elsewhere");
        bad(&format!("{url}/other"), "SECRETKEY", "3", "not as Cloudlog does");
        bad(&format!("http://127.0.0.1:{}", shut_port()), "SECRETKEY", "3", "Cloudlog");
        bad("", "SECRETKEY", "3", "address is needed");
        bad(&url, "", "3", "API key is needed");
    }

    #[test]
    fn hrdlogs_answers_and_what_its_sent() {
        for (status, body, want) in [
            (200, "<?xml version=\"1.0\"?><HrdLog><NewEntry><insert>1</insert></NewEntry></HrdLog>", "sent"),
            (200, "<HrdLog><NewEntry><insert>0</insert></NewEntry></HrdLog>", "sent"),
            (200, "<HrdLog><NewEntry><error>Unknown user</error></NewEntry></HrdLog>", "hold"),
            (200, "<HrdLog><NewEntry><error>Invalid token</error></NewEntry></HrdLog>", "hold"),
            (200, "<HrdLog><NewEntry><Error>Unable to parse ADIF", "reject"),
            (200, "", "retry"),
            (503, "<html>", "retry"),
            (302, "", "retry"),
        ] {
            let o = hrdlog_answer(&Answer { status, body: body.into() });
            assert_eq!(k(&o), want, "{status} {body} {o:?}");
        }
        let asked = Arc::new(Mutex::new(Vec::new()));
        let a2 = asked.clone();
        let url = web(Box::new(move |_, body| {
            a2.lock().unwrap().push(body.to_string());
            Some((200, "<insert>1</insert>".into()))
        }));
        let s = service("hrdlog", json!({ "code": "C0DE" }));
        assert_eq!(kind(&hrdlog_send(&url, &s, &qso("G4ABC"))), "sent");
        let b = asked.lock().unwrap().remove(0);
        assert!(b.starts_with("Callsign=M9PSY&Code=C0DE&App=hl2trx&ADIFData=%3CCALL%3A5%3EG4ABC"), "{b}");
        assert!(b.ends_with("%3CEOR%3E"), "{b}");
        assert_eq!(kind(&hrdlog_send(&url, &service("hrdlog", json!({})), &qso("G4ABC"))), "hold");
        assert_eq!(kind(&hrdlog_send(&format!("http://127.0.0.1:{}", shut_port()), &s, &qso("G4ABC"))), "down");
        assert!(hrdlog_test(&url, &s).unwrap().contains("watch the first one"));
        let gone = web(Box::new(|_, _| None));
        assert_eq!(kind(&hrdlog_send(&gone, &s, &qso("G4ABC"))), "down");
    }

    #[test]
    fn tests_say_what_was_found() {
        let fake = Fake::new(vec![Does::N3fjp("2.2"), Does::Rubbish]);
        let s = local("n3fjp", fake.port);
        assert_eq!(
            test(&s, "").0.unwrap(),
            format!("Reached N3FJP's Amateur Contact Log 7.0 on 127.0.0.1 port {}.", fake.port)
        );
        assert!(test(&s, "").0.unwrap_err().contains("not as an N3FJP program does"));
        let fake = Fake::new(vec![Does::ReadsAndCloses]);
        let m = test(&local("dxkeeper", fake.port), "M9PSY").0.unwrap();
        assert!(m.contains("never answers") && m.contains("QSOs with M9PSY"), "{m}");
        assert_eq!(fake.got(), ["<command:5>check<parameters:5>M9PSY"]);
        let fake = Fake::new(vec![Does::Reads]);
        test(&local("adif", fake.port), "").0.unwrap();
        assert_eq!(fake.got(), [""]);
        for name in ["n3fjp", "dxkeeper", "adif"] {
            assert!(test(&local(name, shut_port()), "").0.unwrap_err().starts_with("nothing is listening on"));
        }
    }

    #[test]
    fn settings_checked() {
        let url = |v: &str| base_url(v).unwrap_or_else(|_| "refused".into());
        for (typed, want) in [
            ("https://log.example.org", "https://log.example.org"),
            ("log.example.org/", "https://log.example.org"),
            ("HTTPS://log.example.org/index.php/dashboard?x=1", "https://log.example.org"),
            ("http://192.168.1.9:8086/cloudlog/", "http://192.168.1.9:8086/cloudlog"),
            ("192.168.1.9:8086", "http://192.168.1.9:8086"),
            ("shack-pc", "http://shack-pc"),
            ("cloudlog.local", "http://cloudlog.local"),
            ("ftp://x", "refused"),
            ("https://", "refused"),
            ("https://user:pw@log.example.org", "refused"),
            ("a b", "refused"),
        ] {
            assert_eq!(url(typed), want, "{typed}");
        }
        assert_eq!(check("adif", "port", "02333").unwrap(), "2333");
        for (s, k, v) in [
            ("adif", "port", "0"),
            ("adif", "port", "65536"),
            ("adif", "port", "x"),
            ("dxkeeper", "port", "65535"),
            ("n1mm", "host", "http://x"),
            ("n1mm", "host", "a b"),
            ("adif", "proto", "sctp"),
            ("wavelog", "station_id", "Home"),
        ] {
            assert!(check(s, k, v).is_err(), "{s} {k} {v}");
        }
        assert_eq!(check("lotw", "host", "a b").unwrap(), "a b", "not ours to check");
        assert_eq!((default_port("dxkeeper"), port(&service("dxkeeper", json!({ "host": "x" })))), (52000, 52001));
        assert!(
            missing("cloudlog", &service("cloudlog", json!({ "url": "x", "api_key": "y" })))
                .unwrap()
                .contains("press Test")
        );
        assert!(missing("cloudlog", &service("cloudlog", cloud("x"))).is_none());
        assert!(missing("n1mm", &service("n1mm", json!({}))).is_some());
        assert_eq!(again_ms("adif", 9), LOCAL_RETRY_MS);
        assert_eq!(again_ms("cloudlog", 9), upload::backoff_ms(9));
    }
}
