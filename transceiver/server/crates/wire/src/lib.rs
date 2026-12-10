//! The WebSocket wire format (plans/transceiver-wire.md): every message is `u8 type, u8 hlen, header…, payload`.
//! Control messages (type 0x01) carry protobuf `ClientMessage` / `ServerMessage`; the hot path (spectrum, audio,
//! meters, PTT) uses fixed little-endian layouts.

pub mod meters;
pub mod spectrum;

/// Generated from `schema/control.proto`.
pub mod pb {
    include!(concat!(env!("OUT_DIR"), "/hl2trx.v1.rs"));
}

pub use prost::Message;

pub const SUBPROTOCOL_RX: &str = "hl2trx.rx.v1";
pub const SUBPROTOCOL_TX: &str = "hl2trx.tx.v1";
pub const PROTOCOL_MINOR: u32 = 0;

pub const TYPE_CONTROL: u8 = 0x01;

/// A control frame: `0x01, 2,` then the protobuf message.
pub fn control(msg: &pb::ServerMessage) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + msg.encoded_len());
    out.push(TYPE_CONTROL);
    out.push(2);
    msg.encode(&mut out).expect("Vec grows");
    out
}

/// Split a binary message into (type, header, payload), checking `hlen`.
pub fn split(frame: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    if frame.len() < 2 || frame[0] == 0 {
        return None;
    }
    let hlen = frame[1] as usize;
    if hlen < 2 || hlen > frame.len() {
        return None;
    }
    Some((frame[0], &frame[..hlen], &frame[hlen..]))
}

/// Parse a client's control frame.
pub fn parse_client(frame: &[u8]) -> Option<pb::ClientMessage> {
    match split(frame)? {
        (TYPE_CONTROL, _, payload) => pb::ClientMessage::decode(payload).ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_roundtrip() {
        let m = pb::ServerMessage {
            req_id: 7,
            msg: Some(pb::server_message::Msg::Pong(pb::Pong { client_ms: 1.5, server_utc_ns: 2, tick: 3 })),
        };
        let f = control(&m);
        let (t, _, p) = split(&f).unwrap();
        assert_eq!(t, TYPE_CONTROL);
        assert_eq!(pb::ServerMessage::decode(p).unwrap(), m);
    }
}
