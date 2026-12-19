//! MQTT 3.1.1's packets, as far as a client at QoS 0 needs them: CONNECT and its CONNACK, PUBLISH both ways (a QoS 1
//! one from the broker acknowledged), SUBSCRIBE and its SUBACK, PINGREQ / PINGRESP and DISCONNECT.

/// The largest packet taken from a broker (a bigger one ends the connection).
pub const MAX_PACKET: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub enum Packet {
    ConnAck {
        code: u8,
    },
    Publish {
        topic: String,
        payload: Vec<u8>,
        retain: bool,
        qos: u8,
        id: Option<u16>,
    },
    SubAck {
        id: u16,
        codes: Vec<u8>,
    },
    PingResp,
    /// Anything else a client doesn't act on (its first byte).
    Other(u8),
}

/// What a CONNACK's refusal means.
pub fn connack_text(code: u8) -> &'static str {
    match code {
        0 => "accepted",
        1 => "the broker doesn't speak MQTT 3.1.1",
        2 => "the broker refused the client id",
        3 => "the broker is unavailable",
        4 => "the broker refused the user name or password",
        5 => "the broker refused: not authorised",
        _ => "the broker refused the connection",
    }
}

fn put_len(out: &mut Vec<u8>, mut n: usize) {
    loop {
        let mut b = (n % 128) as u8;
        n /= 128;
        if n > 0 {
            b |= 0x80;
        }
        out.push(b);
        if n == 0 {
            break;
        }
    }
}

fn put_str(out: &mut Vec<u8>, s: &[u8]) {
    let n = s.len().min(u16::MAX as usize);
    out.extend_from_slice(&(n as u16).to_be_bytes());
    out.extend_from_slice(&s[..n]);
}

fn packet(first: u8, body: Vec<u8>) -> Vec<u8> {
    let mut out = vec![first];
    put_len(&mut out, body.len());
    out.extend(body);
    out
}

pub fn connect(client_id: &str, user: Option<&str>, password: Option<&str>, keep_alive_s: u16) -> Vec<u8> {
    let mut b = Vec::new();
    put_str(&mut b, b"MQTT");
    b.push(4);
    let mut flags = 0x02; // (a clean session)
    if user.is_some() {
        flags |= 0x80;
        if password.is_some() {
            flags |= 0x40;
        }
    }
    b.push(flags);
    b.extend_from_slice(&keep_alive_s.to_be_bytes());
    put_str(&mut b, client_id.as_bytes());
    if let Some(u) = user {
        put_str(&mut b, u.as_bytes());
        if let Some(p) = password {
            put_str(&mut b, p.as_bytes());
        }
    }
    packet(0x10, b)
}

pub fn publish(topic: &str, payload: &[u8], retain: bool) -> Vec<u8> {
    let mut b = Vec::with_capacity(topic.len() + payload.len() + 2);
    put_str(&mut b, topic.as_bytes());
    b.extend_from_slice(payload);
    packet(0x30 | retain as u8, b)
}

pub fn subscribe(id: u16, topics: &[String]) -> Vec<u8> {
    let mut b = id.to_be_bytes().to_vec();
    for t in topics {
        put_str(&mut b, t.as_bytes());
        b.push(0);
    }
    packet(0x82, b)
}

pub fn puback(id: u16) -> Vec<u8> {
    packet(0x40, id.to_be_bytes().to_vec())
}

pub const PINGREQ: [u8; 2] = [0xC0, 0];
pub const DISCONNECT: [u8; 2] = [0xE0, 0];

/// A packet's length from the bytes after its first: (header bytes, body length); None until there are enough;
/// Err: not a length.
pub fn remaining(b: &[u8]) -> Result<Option<(usize, usize)>, String> {
    let mut n = 0usize;
    for i in 0..4 {
        let Some(&x) = b.get(i) else { return Ok(None) };
        n += ((x & 0x7f) as usize) << (7 * i);
        if x & 0x80 == 0 {
            return Ok(Some((i + 1, n)));
        }
    }
    Err("a packet length past 4 bytes".into())
}

/// One packet (its first byte and body).
pub fn parse(first: u8, body: &[u8]) -> Result<Packet, String> {
    let short = || "a short packet".to_string();
    match first >> 4 {
        2 => Ok(Packet::ConnAck { code: *body.get(1).ok_or_else(short)? }),
        3 => {
            let qos = (first >> 1) & 3;
            let n = u16::from_be_bytes([*body.first().ok_or_else(short)?, *body.get(1).ok_or_else(short)?]) as usize;
            let topic = body.get(2..2 + n).ok_or_else(short)?;
            let mut at = 2 + n;
            let id = if qos > 0 {
                let i = u16::from_be_bytes([*body.get(at).ok_or_else(short)?, *body.get(at + 1).ok_or_else(short)?]);
                at += 2;
                Some(i)
            } else {
                None
            };
            Ok(Packet::Publish {
                topic: String::from_utf8_lossy(topic).into_owned(),
                payload: body[at..].to_vec(),
                retain: first & 1 == 1,
                qos,
                id,
            })
        }
        9 => {
            let id = u16::from_be_bytes([*body.first().ok_or_else(short)?, *body.get(1).ok_or_else(short)?]);
            Ok(Packet::SubAck { id, codes: body[2..].to_vec() })
        }
        13 => Ok(Packet::PingResp),
        _ => Ok(Packet::Other(first)),
    }
}

/// Whether a topic filter (with + and #) matches a topic.
pub fn matches(filter: &str, topic: &str) -> bool {
    let mut f = filter.split('/');
    let mut t = topic.split('/');
    loop {
        match (f.next(), t.next()) {
            (Some("#"), _) => return true,
            (Some("+"), Some(_)) => {}
            (Some(a), Some(b)) if a == b => {}
            (None, None) => return true,
            _ => return false,
        }
    }
}

/// A topic or filter a broker takes: not empty, at most 512 bytes, no NUL; a filter's + and # only as whole levels
/// (# last).
pub fn valid_filter(f: &str) -> bool {
    if f.is_empty() || f.len() > 512 || f.contains('\0') {
        return false;
    }
    let levels: Vec<&str> = f.split('/').collect();
    levels.iter().enumerate().all(|(i, l)| match *l {
        "#" => i == levels.len() - 1,
        "+" => true,
        l => !l.contains('+') && !l.contains('#'),
    })
}

/// A topic to publish to: a filter without wildcards.
pub fn valid_topic(t: &str) -> bool {
    valid_filter(t) && !t.contains('+') && !t.contains('#')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_as_the_standard_has_them() {
        // CONNECT: "MQTT", level 4, clean session, keep-alive 30, client id "c".
        assert_eq!(
            connect("c", None, None, 30),
            vec![0x10, 13, 0, 4, b'M', b'Q', b'T', b'T', 4, 0x02, 0, 30, 0, 1, b'c']
        );
        let c = connect("c", Some("u"), Some("p"), 30);
        assert_eq!(c[9], 0xC2);
        assert_eq!(&c[c.len() - 6..], &[0, 1, b'u', 0, 1, b'p']);
        assert_eq!(publish("a/b", b"hi", true), vec![0x31, 7, 0, 3, b'a', b'/', b'b', b'h', b'i']);
        assert_eq!(subscribe(7, &["x/#".into()]), vec![0x82, 8, 0, 7, 0, 3, b'x', b'/', b'#', 0]);
        assert_eq!(puback(0x0102), vec![0x40, 2, 1, 2]);
        // A long body's length in two bytes.
        let p = publish("t", &[0u8; 200], false);
        assert_eq!(&p[..3], &[0x30, 0xCB, 0x01]);
        assert_eq!(remaining(&p[1..]), Ok(Some((2, 203))));
        assert_eq!(remaining(&[0x80]), Ok(None));
        assert!(remaining(&[0x80, 0x80, 0x80, 0x80, 1]).is_err());
    }

    #[test]
    fn packets_read() {
        assert_eq!(parse(0x20, &[0, 5]), Ok(Packet::ConnAck { code: 5 }));
        assert_eq!(
            parse(0x31, &[0, 1, b't', b'v']),
            Ok(Packet::Publish { topic: "t".into(), payload: b"v".to_vec(), retain: true, qos: 0, id: None })
        );
        assert_eq!(
            parse(0x32, &[0, 1, b't', 0, 9, b'v']),
            Ok(Packet::Publish { topic: "t".into(), payload: b"v".to_vec(), retain: false, qos: 1, id: Some(9) })
        );
        assert_eq!(parse(0x90, &[0, 7, 0]), Ok(Packet::SubAck { id: 7, codes: vec![0] }));
        assert_eq!(parse(0xD0, &[]), Ok(Packet::PingResp));
        assert!(parse(0x30, &[0, 5, b'a']).is_err());
        assert_eq!(connack_text(4), "the broker refused the user name or password");
    }

    #[test]
    fn topics_and_filters() {
        assert!(
            matches("a/+/c", "a/b/c") && !matches("a/+/c", "a/b/d") && matches("a/#", "a/b/c") && matches("a/#", "a")
        );
        assert!(matches("x/y", "x/y") && !matches("x/y", "x/y/z") && !matches("x/y/z", "x/y"));
        assert!(valid_filter("a/+/b/#") && !valid_filter("a/#/b") && !valid_filter("a/b+") && !valid_filter(""));
        assert!(valid_topic("hl2trx/radio/state") && !valid_topic("a/+"));
    }
}
