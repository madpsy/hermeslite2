//! The messages against JS8Call's own code: oracle/cases.txt run through oracle/js8_oracle.cpp gave
//! tests/data/oracle.txt. Every message's frames, type bits and tones, every frame as read, every checksum and call must
//! agree.

use js8::pack::{self, Me, Read, What};
use js8::{Speed, code};

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match c {
            '\\' => out.push(match it.next() {
                Some('n') => '\n',
                Some('t') => '\t',
                Some(o) => o,
                None => '\\',
            }),
            c => out.push(c),
        }
    }
    out
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n").replace('\t', "\\t")
}

/// As the oracle writes a frame read: type, heartbeat, alt, compound call, directed parts, extra, message.
fn as_read(r: &Read) -> String {
    let kind = match r.what {
        What::Unknown => 255,
        What::Heartbeat | What::Cq => 0,
        What::Compound => 1,
        What::CompoundDirected => 2,
        What::Directed => 3,
        What::Text => 4,
    };
    let hail = kind == 0;
    let extra: Vec<String> = match (hail, r.grid.is_empty(), r.cmd.is_empty()) {
        (true, ..) => vec![r.grid.clone()],
        (_, false, _) => vec![format!(" {}", r.grid)],
        _ => [&r.cmd, &r.num].into_iter().filter(|s| !s.is_empty()).cloned().collect(),
    };
    let (compound, directed) = match r.what {
        What::Heartbeat | What::Cq | What::Compound => (r.from.clone(), vec![]),
        What::CompoundDirected => (r.to.clone(), [vec![r.from.clone(), r.to.clone()], extra.clone()].concat()),
        What::Directed => {
            let mut v = vec![r.from.clone(), r.to.clone(), r.cmd.clone()];
            v.extend((!r.num.is_empty()).then(|| r.num.clone()));
            (String::new(), v)
        }
        _ => Default::default(),
    };
    format!(
        "{kind}\t{}\t{}\t{}\t{}\t{}\t{}",
        hail as u8,
        (r.what == What::Cq) as u8,
        escape(&compound),
        escape(&directed.join("|")),
        if r.what == What::Directed || r.what == What::Text { String::new() } else { escape(&extra.join(" ")) },
        escape(&r.text)
    )
}

#[test]
fn against_js8call() {
    let cases = include_str!("../oracle/cases.txt");
    let mut answers = include_str!("data/oracle.txt").lines();
    let mut next = || answers.next().expect("an answer");
    let (mut messages, mut frames, mut toned, mut read, mut calls) = (0, 0, 0, 0, 0);
    let mut wrong = Vec::new();
    for case in cases.lines().filter(|l| !l.is_empty()) {
        let f: Vec<&str> = case.split('\t').collect();
        match f[0] {
            "B" => {
                messages += 1;
                let speed = Speed::from_submode(f[6].parse().unwrap()).unwrap();
                let n: usize = next().split_once('\t').unwrap().1.parse().unwrap();
                let want: Vec<&str> = (0..n).map(|_| next()).collect();
                let me = Me { call: f[1], grid: f[2] };
                let got = pack::build(me, f[3], &unescape(f[7]), f[4] == "1", speed == Speed::Normal);
                let ours: Vec<String> = got.iter().map(|g| format!("{}\t{}", g.text, g.kind)).collect();
                let theirs: Vec<String> =
                    want.iter().map(|w| w.split('\t').skip(1).take(2).collect::<Vec<_>>().join("\t")).collect();
                if ours != theirs {
                    let say = |v: &[String]| {
                        v.iter()
                            .map(|l| {
                                let (t, k) = l.split_once('\t').unwrap();
                                format!("[{}|{k}]", pack::read(t, k.parse().unwrap()).text)
                            })
                            .collect::<String>()
                    };
                    wrong.push(format!("{case}\n   ours {}\n theirs {}", say(&ours), say(&theirs)));
                    continue;
                }
                for (g, w) in got.iter().zip(&want) {
                    frames += 1;
                    let w: Vec<&str> = w.splitn(5, '\t').collect();
                    if w[3] != "-" {
                        toned += 1;
                        let t: String =
                            code::tones(&g.text, g.kind, speed).unwrap().iter().map(|t| (b'0' + t) as char).collect();
                        assert_eq!(t, w[3], "{case}");
                    }
                    assert_eq!(as_read(&pack::read(&g.text, g.kind)), w[4], "{case}");
                }
            }
            "D" => {
                read += 1;
                let r = pack::read(f[1], f[2].parse().unwrap());
                // (a command nobody has a name for is an empty part there)
                let w = next().split_once('\t').unwrap().1.replace("|\t", "\t");
                assert_eq!(as_read(&r), w, "{case} {r:?}");
            }
            "K" => assert_eq!(pack::checksum(&unescape(f[1])), &next()[2..], "{case}"),
            "C" => {
                calls += 1;
                let v = pack::valid_call(f[1]);
                let w: Vec<&str> = next().split('\t').collect();
                assert_eq!((v.is_some(), v == Some(true)), (w[1] == "1", w[2] == "1"), "{case}");
            }
            _ => panic!("{case}"),
        }
    }
    assert!(wrong.is_empty(), "{} of {messages} differ:\n{}", wrong.len(), wrong[..wrong.len().min(25)].join("\n"));
    assert!(messages > 7_000 && frames > 18_000 && toned > 1_000 && read > 4_000 && calls > 1_500);
}
