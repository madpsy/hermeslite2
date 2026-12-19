//! OTRSP (K1XM's Open Two Radio Switching Protocol, v0.9), the subset for focus: a contest program's TX and RX focus
//! over a TCP connection, commands ending in a carriage return. TX1 and TX2 say which radio may transmit (they never
//! key: refused while the other one transmits); RX1, RX2 (one radio in both ears, the other muted), RX1S, RX2S (radio 1
//! left, radio 2 right) and RX1R, RX2R (reversed) say what's heard. ?NAME, ?RX and ?TX are answered from the state as
//! it is (whoever changed it last); a query this can't answer, and any query it doesn't know (the bare "?" ping), is
//! echoed back, as the protocol has it. Other commands (AUX outputs, the rest) are ignored. A focus change here is
//! made at once, so a query after it in the same burst answers the new focus (or the old one, refused).

/// What's heard: one radio in both ears, the other muted; or one per ear (stereo or reversed), the focus one being
/// the one typed into.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RxFocus {
    #[default]
    Rx1,
    Rx2,
    Rx1S,
    Rx2S,
    Rx1R,
    Rx2R,
}

impl RxFocus {
    pub const ALL: [RxFocus; 6] =
        [RxFocus::Rx1, RxFocus::Rx2, RxFocus::Rx1S, RxFocus::Rx2S, RxFocus::Rx1R, RxFocus::Rx2R];

    pub fn name(self) -> &'static str {
        match self {
            RxFocus::Rx1 => "RX1",
            RxFocus::Rx2 => "RX2",
            RxFocus::Rx1S => "RX1S",
            RxFocus::Rx2S => "RX2S",
            RxFocus::Rx1R => "RX1R",
            RxFocus::Rx2R => "RX2R",
        }
    }

    pub fn from_name(s: &str) -> Option<RxFocus> {
        RxFocus::ALL.into_iter().find(|r| r.name() == s)
    }

    /// The radio with the RX focus (1 or 2).
    pub fn focus(self) -> u8 {
        match self {
            RxFocus::Rx1 | RxFocus::Rx1S | RxFocus::Rx1R => 1,
            _ => 2,
        }
    }

    /// Where radio `n` (1 or 2) is heard: muted, or its pan (−1 left, 0 both ears, 1 right).
    pub fn place(self, n: u8) -> Place {
        let stereo = |left: u8| Place::Pan(if n == left { -1.0 } else { 1.0 });
        match self {
            RxFocus::Rx1 if n == 1 => Place::Pan(0.0),
            RxFocus::Rx2 if n == 2 => Place::Pan(0.0),
            RxFocus::Rx1 | RxFocus::Rx2 => Place::Muted,
            RxFocus::Rx1S | RxFocus::Rx2S => stereo(1),
            RxFocus::Rx1R | RxFocus::Rx2R => stereo(2),
        }
    }
}

/// A radio's audio as RX focus places it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Muted,
    Pan(f32),
}

/// What a connection reads and changes.
pub trait Focus {
    /// The answers to ?RX and ?TX, None where they can't be given (SO2R off, its radios not chosen): echoed.
    fn rx(&self) -> Option<RxFocus>;
    fn tx(&self) -> Option<u8>;
    /// Changes (refused: why; nothing changed).
    fn set_rx(&self, r: RxFocus) -> Result<(), String>;
    fn set_tx(&self, n: u8) -> Result<(), String>;
}

/// The name ?NAME answers with.
pub const NAME: &str = "hl2trx";
/// A command longer than this (or with a byte that isn't printable) is dropped, up to its end.
const MAX_COMMAND: usize = 15;
/// Commands waiting at most (bytes): more, and the connection is closed.
const MAX_QUEUED: usize = 4096;

/// One connection's framing.
#[derive(Default)]
pub struct Conn {
    buf: Vec<u8>,
    discarding: bool,
}

impl Conn {
    /// Bytes from the program: the answers to send back, and whether to close the connection (too much at once).
    pub fn feed(&mut self, data: &[u8], f: &dyn Focus) -> (Vec<u8>, bool) {
        let mut out = Vec::new();
        let mut queued = 0usize;
        for &b in data {
            if b == b'\r' {
                let cmd = std::mem::take(&mut self.buf);
                if std::mem::take(&mut self.discarding) || cmd.is_empty() {
                    continue;
                }
                queued += cmd.len();
                if queued > MAX_QUEUED {
                    tracing::warn!("OTRSP: too many commands at once: the connection closed");
                    return (out, true);
                }
                out.extend(command(&String::from_utf8_lossy(&cmd), f));
            } else if b == b'\n' && self.buf.is_empty() && !self.discarding {
                // (a CR LF's LF)
            } else if !self.discarding {
                if self.buf.len() >= MAX_COMMAND || !(b' '..=b'~').contains(&b) {
                    tracing::debug!("OTRSP: a malformed or overlong command dropped");
                    self.buf.clear();
                    self.discarding = true;
                } else {
                    self.buf.push(b);
                }
            }
        }
        (out, false)
    }
}

/// One command's answer (most have none).
pub fn command(c: &str, f: &dyn Focus) -> Vec<u8> {
    let line = |s: &str| format!("{s}\r").into_bytes();
    if c == "?NAME" {
        return line(&format!("NAME{NAME}"));
    }
    if c.starts_with('?') {
        let a = match c {
            "?RX" => f.rx().map(|r| r.name().to_string()),
            "?TX" => f.tx().map(|n| format!("TX{n}")),
            _ => None,
        };
        return line(&a.unwrap_or_else(|| c.to_string()));
    }
    let r = match c {
        "TX1" | "TX2" => f.set_tx(if c == "TX1" { 1 } else { 2 }),
        _ => match RxFocus::from_name(c) {
            Some(r) => f.set_rx(r),
            None => {
                tracing::debug!("OTRSP: {c} ignored (not one this server does)");
                return vec![];
            }
        },
    };
    if let Err(e) = r {
        tracing::info!("OTRSP: {c} refused: {e}");
    }
    vec![]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// The focus as a test keeps it: `on` false is SO2R off (nothing answered); `busy` the other radio transmitting.
    struct F {
        on: Cell<bool>,
        rx: Cell<RxFocus>,
        tx: Cell<u8>,
        busy: Cell<u8>,
    }

    impl Focus for F {
        fn rx(&self) -> Option<RxFocus> {
            self.on.get().then(|| self.rx.get())
        }
        fn tx(&self) -> Option<u8> {
            self.on.get().then(|| self.tx.get())
        }
        fn set_rx(&self, r: RxFocus) -> Result<(), String> {
            if !self.on.get() {
                return Err("off".into());
            }
            self.rx.set(r);
            Ok(())
        }
        fn set_tx(&self, n: u8) -> Result<(), String> {
            if !self.on.get() || (self.busy.get() != 0 && self.busy.get() != n) {
                return Err("transmitting".into());
            }
            self.tx.set(n);
            Ok(())
        }
    }

    fn f() -> F {
        F { on: Cell::new(true), rx: Cell::new(RxFocus::Rx1), tx: Cell::new(1), busy: Cell::new(0) }
    }

    fn feed(c: &mut Conn, f: &F, s: &str) -> String {
        let (out, close) = c.feed(s.as_bytes(), f);
        assert!(!close);
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn focus_changes_in_order_and_queries_answer_the_state() {
        let (mut c, f) = (Conn::default(), f());
        assert_eq!(feed(&mut c, &f, "?NAME\r"), "NAMEhl2trx\r");
        assert_eq!(feed(&mut c, &f, "TX2\r?TX\rRX2S\r?RX\r"), "TX2\rRX2S\r", "a burst: each after the one before");
        assert_eq!((f.tx.get(), f.rx.get()), (2, RxFocus::Rx2S));
        // CR LF, and commands split across reads
        assert_eq!(feed(&mut c, &f, "RX1\r\n?R"), "");
        assert_eq!(feed(&mut c, &f, "X\r\n"), "RX1\r");
        // refused while the other transmits: the answer is the focus as it is
        f.busy.set(2);
        assert_eq!(feed(&mut c, &f, "TX1\r?TX\r"), "TX2\r");
        f.busy.set(0);
        assert_eq!(feed(&mut c, &f, "TX1\r?TX\r"), "TX1\r");
    }

    #[test]
    fn unknown_queries_echo_and_unknown_commands_are_ignored() {
        let (mut c, f) = (Conn::default(), f());
        assert_eq!(feed(&mut c, &f, "?\r?AUX1\r?FOO\r"), "?\r?AUX1\r?FOO\r");
        assert_eq!(feed(&mut c, &f, "AUX103\rMIC1\rTX3\rrx1\r"), "", "AUX outputs and the rest: ignored");
        assert_eq!((f.tx.get(), f.rx.get()), (1, RxFocus::Rx1));
        // SO2R off (or its radios not chosen): focus queries echoed, as the protocol has it for what can't be answered
        f.on.set(false);
        assert_eq!(feed(&mut c, &f, "?RX\r?TX\r?NAME\r"), "?RX\r?TX\rNAMEhl2trx\r");
    }

    #[test]
    fn malformed_overlong_and_floods() {
        let (mut c, f) = (Conn::default(), f());
        assert_eq!(feed(&mut c, &f, "?ABCDEFGHIJKLMNOPQRSTUVWXYZ\r?TX\r"), "TX1\r", "overlong: dropped to its end");
        assert_eq!(feed(&mut c, &f, "?T\x01X\r?TX\r"), "TX1\r", "a control byte: dropped");
        assert_eq!(feed(&mut c, &f, "\r\r\n"), "");
        let flood = "RX1S\r".repeat(1200);
        let (_, close) = c.feed(flood.as_bytes(), &f);
        assert!(close, "too much at once: closed");
    }

    #[test]
    fn where_each_radio_is_heard() {
        assert_eq!((RxFocus::Rx1.place(1), RxFocus::Rx1.place(2)), (Place::Pan(0.0), Place::Muted));
        assert_eq!((RxFocus::Rx2.place(1), RxFocus::Rx2.place(2)), (Place::Muted, Place::Pan(0.0)));
        for r in [RxFocus::Rx1S, RxFocus::Rx2S] {
            assert_eq!((r.place(1), r.place(2)), (Place::Pan(-1.0), Place::Pan(1.0)));
        }
        for r in [RxFocus::Rx1R, RxFocus::Rx2R] {
            assert_eq!((r.place(1), r.place(2)), (Place::Pan(1.0), Place::Pan(-1.0)));
        }
        assert_eq!(RxFocus::ALL.map(|r| r.focus()), [1, 2, 1, 2, 1, 2]);
        assert!(RxFocus::ALL.iter().all(|r| RxFocus::from_name(r.name()) == Some(*r)));
    }
}
