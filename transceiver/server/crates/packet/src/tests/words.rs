use super::{CALL, Gen, hashes};
use crate::{ax25, kiss};

const VECTORS: &str = include_str!("../../tests/data/words.txt");

fn escaped(p: &[u8]) -> Vec<u8> {
    p.iter()
        .flat_map(|&b| match b {
            0xc0 => vec![0xdb, 0xdc],
            0xdb => vec![0xdb, 0xdd],
            _ => vec![b],
        })
        .collect()
}

#[test]
fn kiss_in() {
    let mut groups = 0;
    for (n, _, want) in hashes(VECTORS, "kissin") {
        let mut g = Gen::new(100_000 + n as u64);
        let mut s = Vec::new();
        for _ in 0..200 {
            const COMMANDS: [u8; 10] = [0, 0x10, 0x20, 0x30, 0x0c, 0x3c, 0x40, 0xcc, 1, 6];
            let len = 8 + g.below(160);
            let mut f = vec![COMMANDS[g.below(10)]];
            for _ in 1..len {
                let odd = g.below(8) == 0;
                f.push(if !odd {
                    g.below(256) as u8
                } else if g.below(2) != 0 {
                    0xdb
                } else {
                    0xc0
                });
            }
            s.extend(vec![0xc0; g.below(3)]);
            let mut f = escaped(&f);
            if g.below(8) == 0 {
                let at = 6 + g.below(f.len() - 6);
                f[at] = 0xdb;
            }
            s.extend(f);
            s.push(0xc0);
        }
        // (its broken escapes read as the original reads them)
        let mut d = kiss::Decoder::default();
        d.as_original = true;
        let (mut frames, mut at) = (Vec::new(), 0);
        while at < s.len() {
            let most = if g.below(4) != 0 { 5 } else { 700 };
            let c = (1 + g.below(most)).min(s.len() - at);
            frames.extend(d.push(&s[at..at + c]));
            at += c;
        }
        // (it takes four ports, and nothing but frames)
        for port in 0..4 {
            let of: Vec<_> =
                frames.iter().filter(|f| f.port == port && matches!(f.command, kiss::DATA | kiss::ACKMODE)).collect();
            g.number(of.len() as u32);
            for f in of {
                g.data(&[&[f.port << 4 | f.command], &f.data[..]].concat());
            }
        }
        assert_eq!(g.hash, want, "{n}");
        groups += 1;
    }
    assert_eq!(groups, 20);
}

#[test]
fn kiss_out() {
    let mut g = Gen::new(110_000);
    let mut d = kiss::Decoder::default();
    for n in 1..240 {
        let mut f = Vec::new();
        for _ in 0..n {
            f.push(if g.below(3) != 0 {
                g.below(256) as u8
            } else if g.below(2) != 0 {
                0xc0
            } else {
                0xdb
            });
        }
        let out = kiss::encode(n % 4, kiss::DATA, &f);
        g.data(&out);
        assert_eq!(d.push(&out), [kiss::Frame { port: n % 4, command: 0, data: f }]);
    }
    assert_eq!(Some(g.hash), hashes(VECTORS, "kissout").next().map(|v| v.2));
}

/// The paper's own words (Chepponis & Karn, 1987, parts 2 to 4), one by one.
#[test]
fn kiss_by_the_paper() {
    let frame = |port, command, data: &[u8]| kiss::Frame { port, command, data: data.to_vec() };
    let read = |b: &[u8]| kiss::Decoder::default().push(b);
    // FEND, the type (port, command), the data with FEND and FESC transposed, FEND.
    for (port, data, wire) in [
        (0, &b"TEST"[..], &[0xc0, 0x00, 0x54, 0x45, 0x53, 0x54, 0xc0][..]),
        (5, b"Hello", &[0xc0, 0x50, 0x48, 0x65, 0x6c, 0x6c, 0x6f, 0xc0]),
        (0, &[0xc0, 0xdb], &[0xc0, 0x00, 0xdb, 0xdc, 0xdb, 0xdd, 0xc0]),
        // "a TFEND or TFESC received while not in escaped mode is treated as an ordinary data character"
        (1, &[0xdc, 0xdd], &[0xc0, 0x10, 0xdc, 0xdd, 0xc0]),
    ] {
        assert_eq!(kiss::encode(port, kiss::DATA, data), wire);
        assert_eq!(read(wire), [frame(port, 0, data)]);
    }
    // The commands: TXDELAY 500 ms, P 63, a slot of 100 ms, TXtail 10 ms, full duplex; and "exit KISS", 0xFF.
    for (command, b) in
        [(kiss::TXDELAY, 50), (kiss::PERSISTENCE, 63), (kiss::SLOT_TIME, 10), (kiss::TXTAIL, 1), (kiss::FULL_DUPLEX, 1)]
    {
        assert_eq!(read(&[0xc0, 0x20 | command, b, 0xc0]), [frame(2, command, &[b])]);
    }
    assert_eq!([1, 2, 3, 4, 5], [kiss::TXDELAY, kiss::PERSISTENCE, kiss::SLOT_TIME, kiss::TXTAIL, kiss::FULL_DUPLEX]);
    assert_eq!(read(&[0xc0, 0xff, 0xc0]), [frame(15, 15, &[])]);
    // "Two FEND characters in a row should not be interpreted as delimiting an empty frame"; one between two is both's.
    assert_eq!(read(&[0xc0, 0xc0, 0xc0]), []);
    assert_eq!(read(&[0xc0, 0, 1, 0xc0, 0, 2, 0xc0, 0xc0, 0, 3, 0xc0]), [1, 2, 3].map(|b| frame(0, 0, &[b])));
    // "Receipt of any character other than TFESC or TFEND while in escaped mode is an error; no action is taken and
    // frame assembly continues"
    assert_eq!(read(&[0xc0, 0, 1, 0xdb, 0x41, 2, 0xc0]), [frame(0, 0, &[1, 2])]);
    assert_eq!(read(&[0xc0, 0, 1, 0xdb, 0xdb, 0xdc, 2, 0xc0]), [frame(0, 0, &[1, 0xdc, 2])]);
    // "Any intact frame will always be received properly regardless of the starting state of the receiver or corruption
    // of the preceding frame"
    let mut g = Gen::new(7);
    for _ in 0..2_000 {
        let mut d = kiss::Decoder::default();
        let n = g.below(40);
        d.push(&g.frame(n));
        let n = 1 + g.below(60);
        let data = g.frame(n);
        assert_eq!(d.push(&kiss::encode(3, 0, &data)).last(), Some(&frame(3, 0, &data)));
    }
    // "Individual packets at least 1024 bytes long should be allowed": of data, whatever is in front of it.
    const { assert!(ax25::MAX_FRAME >= 1024 + 10 * 7 + 2) };
}

/// The longest frame, every byte escaped, on every port (12's command is a FEND itself), in single bytes; one longer is
/// dropped, and what follows it isn't.
#[test]
fn kiss_limits() {
    let mut d = kiss::Decoder::default();
    for port in 0..16 {
        for (command, n) in [(kiss::DATA, ax25::MAX_FRAME), (kiss::ACKMODE, 2 + ax25::MAX_FRAME), (1, 1), (15, 0)] {
            let f = kiss::Frame { port, command, data: vec![0xc0; n] };
            let out = kiss::encode(port, command, &f.data);
            assert_eq!(out.iter().flat_map(|&b| d.push(&[b])).collect::<Vec<_>>(), [f]);
        }
    }
    let long = [vec![0; 5_000_000], vec![0xc0, 0x00, 0x41, 0xc0]].concat();
    assert_eq!(d.push(&long), [kiss::Frame { port: 0, command: 0, data: vec![0x41] }]);
    // an escape cut off by the end of its frame doesn't reach into the next
    assert_eq!(
        d.push(&[0x00, 0x42, 0xdb, 0xc0, 0x00, 0xdc, 0xc0]).iter().map(|f| f.data[0]).collect::<Vec<_>>(),
        [0x42, 0xdc]
    );
}

#[test]
fn monitor() {
    let (mut said, mut groups) = (0, 0);
    for (n, _, want) in hashes(VECTORS, "monitor") {
        let mut g = Gen::new(120_000 + n as u64);
        for _ in 0..20 {
            let f = g.frame(n);
            let a = f.iter().position(|b| b & 1 != 0).unwrap();
            let named = (0..a).all(|i| i % 7 == 6 || f[i] >> 1 == b' ' || CALL.contains(&(f[i] >> 1)));
            let (c, pid) = (f[a + 1], f.get(a + 2).copied().unwrap_or(0));
            let u = c & 0xef;
            // (what it shows in words here and not there, and an FRMR too short for its three bytes)
            let words = c & 3 == 3 && (u == 0xaf || u == 0xe3 || u == 0x87 && f.len() < a + 5)
                || (c & 1 == 0 || u == 3) && matches!(pid, 0xcf | 0xcc | 0xcd) && f.len() > a + 3;
            if named && !words {
                g.data(&ax25::monitor(&f).unwrap());
                said += 1;
            }
        }
        assert_eq!(g.hash, want, "{n}");
        groups += 1;
    }
    assert!(groups == 315 && said > 3000, "{said}");
}

/// A frame from K1ABC to W2DEF-1.
fn frame(control: u8, rest: &[u8]) -> Vec<u8> {
    let mut f = ax25::ui("K1ABC", "W2DEF-1", &[], b"").unwrap();
    f.truncate(14);
    f.push(control);
    f.extend(rest);
    f
}

#[test]
fn protocols_in_words() {
    let call = |c: &str| {
        let mut a = ax25::ui(c, "X", &[], b"").unwrap()[7..14].to_vec();
        a[6] &= 0xfe;
        a
    };
    let said = |f: &[u8]| ax25::describe(f).split_once('\n').map(|l| l.1.to_string()).unwrap_or_default();
    let net = |control: u8, info: &[&[u8]]| said(&frame(control, &[&[0xcf][..], &info.concat()].concat()));

    assert_eq!(
        ax25::describe(&frame(3, b"\xf0Hello\r\n\rthere\t\x07!\r")),
        "Fm K1ABC To W2DEF-1 <UI C  pid=F0 Len=17>\nHello\nthere\t!"
    );
    assert_eq!(ax25::describe(&frame(0x51, b"")), "Fm K1ABC To W2DEF-1 <RR C  P R2>");
    // (UTF-8, or else each byte a letter)
    assert!(said(&frame(3, &[&[0xf0], "é".as_bytes()].concat())) == "é" && said(&frame(3, b"\xf0\xe9")) == "é");

    let (a, b) = (call("G8BPQ-2"), call("M0ABC"));
    let nodes = net(3, &[b"\xffLDSBPQ", &a, b"BPQ   ", &b, &[200], &b, b"ABCDEF", &a, &[7], &[1, 2]]);
    assert_eq!(
        nodes,
        "NODES broadcast from LDSBPQ\n  BPQ:G8BPQ-2 via M0ABC qlty=200\n  ABCDEF:M0ABC via G8BPQ-2 qlty=7"
    );
    let l4 = |op: &[u8], data: &[u8]| net(0, &[&a, &b, op, data]);
    let head = "NET/ROM\n  G8BPQ-2 to M0ABC ttl 25 cct=0A0B ";
    assert_eq!(l4(&[25, 10, 11, 3, 4, 5], b"text\r"), format!("{head}<INFO S3 R4>:\ntext"));
    assert_eq!(
        l4(&[25, 10, 11, 0, 0, 1], &[&[4][..], &b, &a, &[60, 0]].concat()),
        format!("{head}<CON REQ> w=4 M0ABC at G8BPQ-2 t/o 60")
    );
    assert_eq!(l4(&[25, 10, 11, 0x1f, 2, 2], &[4]), format!("{head}<CON ACK> w=4 my cct=1F02"));
    assert_eq!(l4(&[25, 10, 11, 0, 0, 0x82], &[4]), format!("{head}<CON NAK> - BUSY"));
    assert_eq!(l4(&[25, 10, 11, 0, 9, 0x46], &[]), format!("{head}<INFO ACK R9> N"));
    assert_eq!(l4(&[25, 10, 11, 0, 9, 3], &[]), format!("{head}<DISC REQ>"));
    let rif = net(0, &[b"\xff", &a, &[2, 1, 4], &[5, 0], b"BPQ", &[6, 1, 44, 1, 2, 3], &[0], &b, &[1, 0, 9, 0]]);
    assert_eq!(rif, "INP3 RIF:\n Alias  Call  Hops  RTT\n    BPQ:G8BPQ-2 2 260 44.1.2.3\n       :M0ABC 1 09");

    let mut ip = vec![0x45, 0, 0, 84, 0, 0, 0x40, 0, 64, 1, 0, 0, 44, 131, 1, 2, 44, 131, 1, 3, 8, 0];
    assert_eq!(said(&frame(3, &[&[0xcc], &ip[..]].concat())), "IP 44.131.1.2>44.131.1.3 LEN:84 DF ICMP Echo Request");
    (ip[9], ip[6], ip[7]) = (6, 0x20, 0);
    ip.extend([23, 4, 0]);
    assert_eq!(
        said(&frame(3, &[&[0xcc], &ip[..]].concat())),
        "IP 44.131.1.2>44.131.1.3 LEN:84 MF TCP Src 2048 Dest 5892"
    );
    ip[7] = 5;
    assert_eq!(said(&frame(3, &[&[0xcc], &ip[..]].concat())), "IP 44.131.1.2>44.131.1.3 LEN:84 MF Offset 40");
    let arp = |op: u8| [&[0xcd, 0, 3, 0, 0xcc, 7, 4, 0, op][..], &a, &[44, 1, 1, 1], &[0; 7], &[44, 1, 1, 2]].concat();
    assert_eq!(said(&frame(3, &arp(1))), "ARP Request who has 44.1.1.2? Tell 44.1.1.1");
    assert_eq!(said(&frame(3, &arp(2))), "ARP Reply 44.1.1.1 is at G8BPQ-2 Tell 44.1.1.2");
    let xid = [0x82, 0x80, 0, 14, 2, 2, 0, 0x20, 3, 3, 0x86, 0xa8, 2, 6, 2, 8, 0, 8, 1, 7];
    assert_eq!(said(&frame(0xbf, &xid)), "2=20 3=86a802 RX Paclen=256 RX Window=7");
    assert_eq!(said(&frame(0xf3, b"echo")), "echo");
}

#[test]
fn valid_frames() {
    let ok = ax25::ui("K1ABC", "W2DEF-1", &["A", "B", "C", "D", "E", "F", "G", "H"], b"").unwrap();
    assert!(ax25::valid(&ok) && ax25::valid(&frame(0x3f, b"")) && ax25::valid(&frame(0, &[0xcf])));
    // (the protocols the original knows)
    let known: Vec<u8> = (0..=255).filter(|&p| ax25::valid(&frame(3, &[p]))).collect();
    assert_eq!(known, [0, 6, 7, 8, 0xc4, 0xcc, 0xcd, 0xce, 0xcf, 0xf0]);
    let nine = [&ok[..7], &ok[..]].concat();
    let mut odd = ok.clone();
    odd[3] |= 1;
    let mut misplaced = ok.clone();
    misplaced[24] |= 1;
    for bad in [&[][..], &frame(3, b""), &frame(0, &[0x42]), &frame(3, b"")[..14], &nine, &odd, &misplaced, &[0; 80]] {
        assert!(!ax25::valid(bad), "{bad:?}");
    }
}

#[test]
fn fuzz() {
    let mut g = Gen::new(29);
    let mut d = kiss::Decoder::default();
    for i in 0..60_000 {
        let n = g.below(120);
        let mut f = if i % 2 == 0 { g.bytes(n) } else { g.frame(n) };
        if i % 2 != 0 {
            // (each protocol, cut and damaged anywhere)
            let at = f.iter().position(|b| b & 1 != 0).unwrap() + 1;
            f.truncate(at);
            f.extend([[0, 3, 0xaf][g.below(3)], [0xcf, 0xcc, 0xcd][g.below(3)]]);
            f.extend(
                (0..n).map(
                    |_| if g.below(2) != 0 { g.below(256) as u8 } else { [0xff, 0, 1, 5, 0x82, 0x80][g.below(6)] },
                ),
            );
        }
        ax25::describe(&f);
        ax25::parts(&f);
        ax25::valid(&f);
        d.push(&f);
    }
}
