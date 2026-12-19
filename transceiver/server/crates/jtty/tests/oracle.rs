//! The encoder against WSJT-X 3.3.0-beta13's own functions: oracle/cases.txt run through oracle/jtty_oracle.cpp
//! (linked with WSJT-X's Release build) gave tests/data/oracle.txt. Every prepared text, every encoded message
//! (status, segments, their texts, frames, tones and frame starts, under each profile, final and not) and the
//! waveforms' sampled points must agree.

use jtty::plan::{self, OpenMessage, Plan};
use jtty::text::{self, Encoded};
use jtty::{Profile, frame_string};

/// The waveform is computed as WSJT-X computes it, so its samples are WSJT-X's (printed to round-trip) but in
/// the ramps, whose cosine is the platform's cosf.
const RAMP_TOL: f32 = 1e-6;

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('0') => out.push('\0'),
                Some(o) => out.push(o),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "\\r").replace('\t', "\\t").replace('\0', "\\0")
}

fn points(text: &str) -> Vec<(usize, f64)> {
    text.split('\t')
        .skip(2)
        .map(|iv| {
            let (i, v) = iv.split_once(':').unwrap();
            (i.parse().unwrap(), v.parse().unwrap())
        })
        .collect()
}

#[test]
fn against_wsjtx() {
    let cases = include_str!("../oracle/cases.txt");
    let answers: Vec<&str> = include_str!("data/oracle.txt").lines().collect();
    let mut at = 0;
    let mut next = || {
        let a = answers[at];
        at += 1;
        a
    };
    let (mut texts, mut segments, mut waves, mut points_checked, mut plans) = (0, 0, 0, 0, 0);
    let mut open = OpenMessage::default();
    for case in cases.lines().filter(|l| !l.is_empty()) {
        let f: Vec<&str> = case.split('\t').collect();
        match f[0] {
            "P" => {
                let (p, sub) = text::prepare(&unescape(f[1]));
                assert_eq!(format!("P\t{}\t{}", sub as u8, escape(&String::from_utf16_lossy(&p))), next(), "{case}");
            }
            "T" => {
                texts += 1;
                let profile = Profile::from_index(f[1].parse().unwrap()).unwrap();
                let e = text::encode(&unescape(f[3]), profile, f[2] == "1");
                let head: Vec<&str> = next().split('\t').collect();
                let n: usize = head[3].parse().unwrap();
                let want: Vec<&str> = (0..n).map(|_| next()).collect();
                match e {
                    Encoded::Empty => assert_eq!(head[1], "1", "{case}"),
                    Encoded::Failed => assert_eq!(head[1], "2", "{case}"),
                    Encoded::Encoded { segments: s, substituted } => {
                        assert_eq!((head[1], head[2]), ("0", if substituted { "1" } else { "0" }), "{case}");
                        assert_eq!(s.len(), n, "{case}");
                        for (s, w) in s.iter().zip(&want) {
                            segments += 1;
                            let frames: Vec<String> = s.frames.iter().map(|&f| frame_string(f)).collect();
                            let tones: String = s.tones.iter().map(|&t| (b'0' + t) as char).collect();
                            let starts: Vec<String> = s.frame_starts.iter().map(|v| v.to_string()).collect();
                            let got = format!(
                                "S\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                                s.last as u8,
                                s.source_offset,
                                s.source_length,
                                escape(&s.source),
                                escape(&s.text),
                                frames.join(","),
                                tones,
                                starts.join(",")
                            );
                            assert_eq!(&got, w, "{case}");
                        }
                    }
                }
            }
            "W" => {
                waves += 1;
                let tones: Vec<u8> = f[1].bytes().map(|c| c - b'0').collect();
                let f0: f32 = f[2].parse().unwrap();
                let rate: u32 = f[3].parse().unwrap();
                let w = jtty::wave(&tones, f0, rate);
                let real = next();
                assert_eq!(w.len(), real.split('\t').nth(1).unwrap().parse::<usize>().unwrap(), "{case:.40}");
                let nramp = jtty::samples_per_symbol(rate) / 8;
                let in_ramp = |i: usize| i < nramp || i >= w.len() - nramp;
                for (i, v) in points(real) {
                    let d = (w[i] - v as f32).abs();
                    assert!(d == 0.0 || in_ramp(i) && d < RAMP_TOL, "wave {waves} [{i}]: {} (WSJT-X {v})", w[i]);
                    points_checked += 1;
                }
                let pcm = jtty::pcm16(&w);
                for (i, v) in points(next()) {
                    let d = (pcm[i] as i32 - v as i32).abs();
                    assert!(d == 0 || in_ramp(i) && d <= 1, "pcm {waves} [{i}]: {} (WSJT-X {v})", pcm[i]);
                }
            }
            "M" => {
                next(); // the macros' own test
            }
            "H" => {
                let head: Vec<&str> = next().split('\t').collect();
                let n: usize = head[2].parse().unwrap();
                let want: Vec<&str> = (0..n).map(|_| next()).collect();
                let text = unescape(f[4]);
                if text.contains('%') {
                    // (WSJT-X expands it as a macro: the page does, before it gets here; a chain goes on from it)
                    if head[1] == "0" {
                        open = OpenMessage { columns: head[4].parse().unwrap(), separator: head[5] == "1" };
                    }
                    continue;
                }
                plans += 1;
                if f[3] != "c" {
                    let (c, s) = f[3].split_once(',').unwrap();
                    open = OpenMessage { columns: c.parse().unwrap(), separator: s == "1" };
                }
                let profile = Profile::from_index(f[1].parse().unwrap()).unwrap();
                let mut after = open;
                let got = plan::plan(&text, profile, f[2] == "1", &mut after);
                match got {
                    Plan::Empty => assert_eq!(head[1], "1", "{case}"),
                    Plan::Failed => assert_eq!(head[1], "2", "{case}"),
                    Plan::Planned { segments, substituted } => {
                        assert_eq!((head[1], head[3]), ("0", if substituted { "1" } else { "0" }), "{case}");
                        assert_eq!(
                            (head[4], head[5]),
                            (after.columns.to_string().as_str(), if after.separator { "1" } else { "0" }),
                            "{case}"
                        );
                        assert_eq!(segments.len(), n, "{case}");
                        for (p, w) in segments.iter().zip(&want) {
                            let s = &p.segment;
                            let frames: Vec<String> = s.frames.iter().map(|&f| frame_string(f)).collect();
                            let source: Vec<u16> = s.source.encode_utf16().collect();
                            let got = format!(
                                "G\t{}\t{}\t{}\t{}",
                                s.last as u8,
                                escape(&String::from_utf16_lossy(text::trimmed(&source))),
                                escape(&s.text),
                                frames.join(",")
                            );
                            assert_eq!(&got, w, "{case}");
                        }
                        open = after;
                    }
                }
            }
            other => panic!("case {other}"),
        }
    }
    assert_eq!(at, answers.len(), "every answer read");
    assert!(texts > 7000 && segments > 6000 && waves == 5 && points_checked > 500 && plans > 10000, "{plans}");
}
