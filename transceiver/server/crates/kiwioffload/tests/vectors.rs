//! The decoder against byte streams made by kiwi-offload's own C (kbridge's structs, the gateware packer's
//! arithmetic, kbridge's group decoding, its waterfall row encoder and its datagram cutting): see data/README.md.
//! Every decoded event is compared with the line the C wrote for it in data/expected.txt.

use kiwioffload::decode::{Decoder, Event, Resync, unpack_group};
use std::collections::BTreeMap;

fn data(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn fnv(b: &[u8]) -> u32 {
    let mut h = 2_166_136_261u32;
    for &x in b {
        h ^= x as u32;
        h = h.wrapping_mul(16_777_619);
    }
    h
}

fn iq_bytes(iq: &[[i16; 2]]) -> Vec<u8> {
    iq.iter().flat_map(|[re, im]| re.to_le_bytes().into_iter().chain(im.to_le_bytes())).collect()
}

/// Lines by key: S, T, W, P by kind; M, I and G by kind and DDC ("I3" holds DDC 3's samples and gaps in order).
type Lines = BTreeMap<String, Vec<String>>;

fn key_of(line: &str) -> String {
    let k = line.split(' ').next().unwrap();
    match k.as_bytes()[0] {
        b'G' => format!("I{}", &k[1..]),
        _ => k.to_string(),
    }
}

fn expected() -> Lines {
    let mut m = Lines::new();
    for l in String::from_utf8(data("expected.txt")).unwrap().lines() {
        m.entry(key_of(l)).or_default().push(l.to_string());
    }
    m
}

/// The decoder's events as the C writes them.
#[derive(Default)]
struct Collect {
    lines: Lines,
    resyncs: u32,
}

impl Collect {
    fn ev(&mut self, e: Event) {
        let line = match e {
            Event::Slice(m) => format!(
                "S slice={} ddc={} rel={} status={} R={} gain={} lanes={} bits={} freq={:.3} fs={:.6} msg={}",
                m.slice,
                m.ddc.map_or(-1, |d| d as i32),
                m.rel,
                match m.status {
                    kiwioffload::SliceStatus::Active => 0,
                    kiwioffload::SliceStatus::Deleted => 1,
                    kiwioffload::SliceStatus::Refused => 2,
                    kiwioffload::SliceStatus::Preempted => 3,
                    kiwioffload::SliceStatus::Other(x) => x,
                },
                m.r,
                m.gain,
                m.lanes as u32,
                m.bits,
                m.freq_hz,
                m.fs,
                m.msg
            ),
            Event::Time(t) => format!(
                "T src={} ticks={} utc={:.9} adc={:.6} age={:.6} c0={:.3} c1={:.3} seq={}",
                t.src.code(),
                t.map_ticks,
                t.map_utc,
                t.adc_hz,
                t.age_s,
                t.t_off_c0,
                t.t_off_c1,
                t.seq
            ),
            Event::Marker(m) => format!(
                "M{} epoch={} R={} gain={} bits={} lanes={} en={} rtick={}",
                m.ddc, m.epoch, m.r, m.gain, m.bits, m.lanes as u32, m.enabled as u32, m.rtick
            ),
            Event::Samples { ddc, index, iq, .. } => {
                // (the C writes every 16th group's samples in full: matched below whichever form it is in)
                let full: Vec<String> = iq.iter().map(|[re, im]| format!("{re},{im}")).collect();
                format!(
                    "I{ddc} index={index} n={} hash={:08x}|I{ddc} index={index} {}",
                    iq.len(),
                    fnv(&iq_bytes(iq)),
                    full.join(" ")
                )
            }
            Event::Gap { ddc, index, samples } => format!("G{ddc} index={index} samples={samples}"),
            Event::Waterfall { header: h, codes } => format!(
                "W seq={} snap={} flags={} nbins={} db0={} step={} full={} hash={:08x}",
                h.seq,
                h.snap_id,
                h.flags,
                h.nbins,
                h.db0_x10,
                h.step_x100,
                h.full() as u32,
                fnv(codes)
            ),
            Event::WaterfallRefused { seq, base_seq } => format!("W refused seq={seq} base={base_seq}"),
            Event::Snapshot { id, samples } => {
                let b: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
                format!("P id={id} hash={:08x}", fnv(&b))
            }
            Event::Info(_) => "J".into(),
            Event::Resync(_) => {
                self.resyncs += 1;
                return;
            }
        };
        let k = key_of(&line);
        self.lines.entry(k).or_default().push(line);
    }
}

/// A sample line matches the C's in either of its forms.
fn same(got: &str, want: &str) -> bool {
    match got.split_once('|') {
        Some((hashed, full)) => want == hashed || want == full,
        None => got == want,
    }
}

fn compare_all(got: &Lines, want: &Lines) {
    assert_eq!(got.keys().collect::<Vec<_>>(), want.keys().collect::<Vec<_>>());
    for (k, w) in want {
        let g = &got[k];
        assert_eq!(g.len(), w.len(), "{k}: {} lines, the C wrote {}", g.len(), w.len());
        for (i, (a, b)) in g.iter().zip(w).enumerate() {
            assert!(same(a, b), "{k} line {i}:\n got  {a}\n want {b}");
        }
    }
}

/// Every data group kind the packer makes (8-16 bits, every exponent, saturation): decoded exactly as kbridge does,
/// and within the packer's rounding of what went in (re from the gateware's Q, im from its I).
#[test]
fn groups_decode_as_kbridges() {
    let d = data("groups.bin");
    let (mut o, mut n, mut exps) = (0, 0, [0u32; 16]);
    while o < d.len() {
        let (m, tag, e, s) = (d[o], d[o + 1], d[o + 2] as u32, d[o + 3] as usize);
        o += 4;
        let rd = |o: &mut usize| {
            let v = i16::from_le_bytes([d[*o], d[*o + 1]]);
            *o += 2;
            v
        };
        let input: Vec<[i16; 2]> = (0..s).map(|_| [rd(&mut o), rd(&mut o)]).collect();
        let mut g = [0u32; 16];
        for w in g.iter_mut() {
            *w = u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
            o += 4;
        }
        let want: Vec<[i16; 2]> = (0..s).map(|_| [rd(&mut o), rd(&mut o)]).collect();
        assert_eq!((g[0] >> 28, (g[0] >> 24) & 15), (tag as u32, e));
        let mut got = Vec::new();
        unpack_group(&g, m, &mut got);
        assert_eq!(got, want, "group {n} ({m} bits, e {e})");
        for (k, (x, [i_gw, q_gw])) in got.iter().zip(&input).enumerate() {
            let tol = 1i32 << e;
            assert!((x[0] as i32 - *q_gw as i32).abs() <= tol, "group {n} sample {k}: re {} from Q {q_gw}", x[0]);
            assert!((x[1] as i32 - *i_gw as i32).abs() <= tol, "group {n} sample {k}: im {} from I {i_gw}", x[1]);
        }
        exps[e as usize] += 1;
        n += 1;
    }
    assert!(n > 200, "{n} groups");
    assert!(exps[0] > 0 && exps[8] > 0, "every exponent: {exps:?}");
}

/// The whole stream on a TCP connection, read in pieces of every size.
#[test]
fn tcp_stream() {
    let s = data("stream.tcp");
    let want = expected();
    for piece in [1usize, 7, 1460, 65536] {
        let mut d = Decoder::new();
        let mut c = Collect::default();
        for p in s.chunks(piece) {
            d.stream(p, &mut |e| c.ev(e));
        }
        compare_all(&c.lines, &want);
        assert_eq!(c.resyncs, 0, "piece {piece}");
        assert_eq!(d.stats.bad_groups, 0);
        assert_eq!(d.stats.realigns, 0);
    }
}

fn datagrams(name: &str) -> Vec<Vec<u8>> {
    let b = data(name);
    let n = u32::from_le_bytes(b[0..4].try_into().unwrap()) as usize;
    let mut o = 4;
    let mut v = Vec::new();
    for _ in 0..n {
        let len = u16::from_le_bytes([b[o], b[o + 1]]) as usize;
        v.push(b[o + 2..o + 2 + len].to_vec());
        o += 2 + len;
    }
    assert_eq!(o, b.len());
    v
}

/// The stream cut into datagrams as kbridge cuts it (1460-byte payloads, and 97-byte ones: frames across many).
#[test]
fn udp_datagrams() {
    let want = expected();
    for f in ["stream_1460.kod", "stream_97.kod"] {
        let dg = datagrams(f);
        let mut d = Decoder::new();
        let mut c = Collect::default();
        for p in &dg {
            d.datagram(p, &mut |e| c.ev(e));
        }
        compare_all(&c.lines, &want);
        assert_eq!((c.resyncs, d.stats.lost), (0, 0), "{f}");
    }
}

/// Datagrams reordered within the window: put back in order, nothing lost.
#[test]
fn udp_reordered() {
    let want = expected();
    let mut dg = datagrams("stream_97.kod");
    // swap neighbours, and move one 20 places later
    for i in (10..dg.len() - 1).step_by(37) {
        dg.swap(i, i + 1);
    }
    let x = dg.remove(500);
    dg.insert(520, x);
    let mut d = Decoder::new();
    let mut c = Collect::default();
    for p in &dg {
        d.datagram(p, &mut |e| c.ev(e));
    }
    compare_all(&c.lines, &want);
    assert_eq!((c.resyncs, d.stats.lost), (0, 0));
}

/// Datagrams lost: the stream found again; every sample given is one the C sent, at its index; what is missing is
/// reported as gaps (counted by the next SYNC), never more than was sent; the samples come in order per DDC.
#[test]
fn udp_lost() {
    let want = expected();
    // the C's samples by DDC and index, and how many there are
    let mut sent: BTreeMap<(String, u64), String> = BTreeMap::new();
    let mut total: BTreeMap<String, u64> = BTreeMap::new();
    for (k, lines) in &want {
        if !k.starts_with('I') {
            continue;
        }
        for l in lines.iter().filter(|l| l.starts_with('I')) {
            let idx: u64 = l.split(' ').nth(1).unwrap()[6..].parse().unwrap();
            sent.insert((k.clone(), idx), l.clone());
        }
        let last = lines.iter().rev().find(|l| l.starts_with('I')).unwrap();
        let idx: u64 = last.split(' ').nth(1).unwrap()[6..].parse().unwrap();
        let n = match last.split(' ').nth(2) {
            Some(x) if x.starts_with("n=") => x[2..].parse::<u64>().unwrap(),
            _ => last.split(' ').count() as u64 - 2,
        };
        total.insert(k.clone(), idx + n);
    }
    for (f, lost) in [("stream_1460.kod", vec![3usize]), ("stream_97.kod", vec![150, 151, 152, 500])] {
        let dg = datagrams(f);
        let mut d = Decoder::new();
        let mut c = Collect::default();
        for (i, p) in dg.iter().enumerate() {
            if !lost.contains(&i) {
                d.datagram(p, &mut |e| c.ev(e));
            }
        }
        assert!(c.resyncs >= 1 && d.stats.lost >= 1, "{f}");
        for (k, lines) in &c.lines {
            if !k.starts_with('I') {
                continue;
            }
            let (mut end, mut got) = (0u64, 0u64);
            for l in lines {
                let first = l.split('|').next().unwrap();
                let idx: u64 = first.split(' ').nth(1).unwrap()[6..].parse().unwrap();
                assert!(idx >= end, "{f} {k}: out of order at {l}");
                if first.starts_with('G') {
                    let n: u64 = first.split(' ').nth(2).unwrap()[8..].parse().unwrap();
                    end = idx + n;
                    continue;
                }
                // Groups held after a loss are placed back from the next SYNC as one run, so those before a group the
                // FPGA dropped inside that run land late by the drop (DDC 0 lost 3 groups of 21 at group 100, DDC 4
                // one of 15 at group 50): inherent, the SYNC says how many were dropped, not where.
                let shift = match k.as_str() {
                    "I0" => 63,
                    "I4" => 15,
                    _ => 0,
                };
                let ok = sent.get(&(k.clone(), idx)).is_some_and(|w| same(l, w))
                    || (shift > 0 && idx >= shift && {
                        let moved = l.replace(&format!("index={idx} "), &format!("index={} ", idx - shift));
                        sent.get(&(k.clone(), idx - shift)).is_some_and(|w| same(&moved, w))
                    });
                assert!(ok, "{f} {k}: {l}\n sent {:?}", sent.get(&(k.clone(), idx)));
                let n: u64 = first.split(' ').nth(2).unwrap()[2..].parse().unwrap();
                end = idx + n;
                got += n;
            }
            assert!(got <= total[k], "{f} {k}");
            // (DDC 1's 100 groups have no SYNC after its first: what follows a loss stays held)
            assert!(k == "I1" || got * 2 >= total[k], "{f} {k}: only {got} of {}", total[k]);
        }
        // the slice messages and time frames in lost datagrams are lost; the rest match
        for k in ["S", "T"] {
            for l in c.lines.get(k).into_iter().flatten() {
                assert!(want[k].contains(l), "{f}: {l}");
            }
        }
    }
}

/// A TCP stream with bytes corrupted inside a frame's header: the frame is skipped, the next one found.
#[test]
fn tcp_bad_frame_skipped() {
    let mut s = data("stream.tcp");
    // the first KOW2 header after 60000 bytes: its magic broken
    let at = (60_000..s.len() - 4).find(|&i| s[i..i + 4] == *b"KOW2").unwrap();
    s[at] = b'X';
    let mut d = Decoder::new();
    let mut c = Collect::default();
    d.stream(&s, &mut |e| c.ev(e));
    assert_eq!(c.resyncs, 1);
    assert_eq!(d.stats.bad_frames, 1);
    let want = expected();
    for k in ["S", "T", "W", "M0", "M1", "M2", "M3", "M4"] {
        assert_eq!(c.lines.get(k), want.get(k), "{k}");
    }
    // (the snapshot's chunks in the frame lost: it never completes)
    assert!(c.lines.get("P").is_none_or(|p| p == &want["P"]));
    // every DDC's groups after the break held until its next SYNC (at group 128: DDC 1, 100 groups long, has none)
    for k in ["I0", "I1", "I2", "I3", "I4"] {
        let n = c.lines[k].iter().filter(|l| l.starts_with('I')).count();
        let m = want[k].iter().filter(|l| l.starts_with('I')).count();
        assert!(n < m && (k == "I1" || n * 10 >= m * 7), "{k}: {n} of {m}");
    }
    let _ = Resync::BadFrame;
}
