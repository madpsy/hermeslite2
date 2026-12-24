//! Made-up bands for the receiver's checks (web/js8/check.sh): a 12 kHz WAV of noise and this crate's signals, the
//! callsigns and texts invented, and what's in it.
//!
//!   js8air SET SPEED VALUE PERIODS SEED NAME     NAME.wav and NAME.txt, a line a frame: at (s), submode, dt, Hz, dB,
//!                                                frame, type bits
//!   js8air score NAME.txt OUT...                 how many of them each js8-decode output has, and what nobody sent
//!
//! SPEED: a speed's name, or "all" (the four JS8Call 2 decodes, by turns). SNRs are in 2500 Hz. SET, its VALUE:
//!   snr   dB                    fsk   dB, keyed abruptly as JS8Call does     clock  tenths of a second late
//!   edge  the lowest tone's Hz  drift Hz a frame       fade  Rayleigh, its Doppler in tenths of a Hz
//!   pair  two on one frequency, the second VALUE dB down      near  two VALUE Hz apart
//!   crowd VALUE frames a period     clip  dB over full scale     dc  an offset, thousandths of full scale
//!   loud  one 50 dB up beside a weak one, VALUE Hz away       talk  VALUE stations sending whole messages
//!   noise nothing but    say   every kind of message, dB over what's well heard (NAME.said: at, from, to, typed)
use js8::{SYMBOLS, Speed, code, pack};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

const RATE: f64 = 12_000.0;
/// The noise's level, of 32768.
const NOISE: f64 = 600.0;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn gauss(&mut self) -> f64 {
        (-2.0 * (1.0 - self.next()).ln()).sqrt() * (std::f64::consts::TAU * self.next()).cos()
    }
    fn between(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.next()
    }
    fn of<T: Copy>(&mut self, v: &[T]) -> T {
        v[(self.next() * v.len() as f64) as usize]
    }
}

/// JS8Call's own keying: each tone at once, the phase carried on; `drift` Hz over the frame.
fn abrupt(tones: &[u8; SYMBOLS], speed: Speed, f0: f64, drift: f64) -> Vec<f32> {
    let (mut phase, n) = (0f64, (SYMBOLS * speed.nsps()) as f64);
    let mut out = Vec::new();
    for t in tones {
        for _ in 0..speed.nsps() {
            out.push(phase.sin() as f32);
            let f = f0 + *t as f64 * speed.tone_spacing() + drift * out.len() as f64 / n;
            phase += std::f64::consts::TAU * f / RATE;
        }
    }
    out
}

/// A frame on the air: when, how, what.
struct Put {
    at: f64,
    dt: f64,
    hz: f64,
    db: f64,
    speed: Speed,
    text: String,
    kind: u8,
    keyed: bool,
    drift: f64,
    fade: f64,
}

struct Air {
    x: Vec<f32>,
    truth: String,
    r: Rng,
}

impl Air {
    fn frame(&mut self) -> (String, u8) {
        let t = (0..12).map(|_| code::ALPHABET[(self.r.next() * 64.0) as usize] as char).collect();
        (t, (self.r.next() * 8.0) as u8)
    }

    fn put(&mut self, p: Put) {
        let tones = code::tones(&p.text, p.kind, p.speed).unwrap();
        let w = if p.keyed || p.drift != 0.0 {
            abrupt(&tones, p.speed, p.hz, p.drift)
        } else {
            js8::wave(&tones, p.speed, p.hz as f32, RATE as u32)
        };
        let a = (2.0 * 10f64.powf(p.db / 10.0) * NOISE * NOISE * 2_500.0 / (RATE / 2.0)).sqrt();
        let start = ((p.at + p.speed.start_ms() as f64 / 1e3 + p.dt) * RATE).round() as i64;
        // (fading: a complex gain of a few sines, its mean power 1)
        let rays: Vec<(f64, f64, f64, f64)> =
            (0..12).map(|_| (p.fade * self.r.gauss(), self.r.next(), self.r.gauss(), self.r.gauss())).collect();
        for (i, s) in w.iter().enumerate() {
            let at = start + i as i64;
            if !(0..self.x.len() as i64).contains(&at) {
                continue;
            }
            let g = if p.fade > 0.0 {
                let t = i as f64 / RATE;
                let (mut c, mut q) = (0.0, 0.0);
                for (f, ph, a, b) in &rays {
                    let (sin, cos) = (std::f64::consts::TAU * (f * t + ph)).sin_cos();
                    c += a * cos;
                    q += b * sin;
                }
                ((c * c + q * q) / 12.0).sqrt()
            } else {
                1.0
            };
            self.x[at as usize] += (a * g * *s as f64) as f32;
        }
        let (n, dt, hz, db) = (p.speed.submode(), p.dt, p.hz, p.db);
        writeln!(self.truth, "{:.1}\t{n}\t{dt:.3}\t{hz:.2}\t{db:.1}\t{}\t{}", p.at, p.text, p.kind).unwrap();
    }
}

/// A level well heard: 5 dB over the least.
fn well(s: Speed) -> f64 {
    -14.3 + 10.0 * (1920.0 / s.nsps() as f64).log10()
}

const CALLS: [&str; 8] = ["K1ABC", "W9XYZ", "G4ABC", "DL1ABC", "JA1XYZ", "VK3ABC", "F/G4ABC", "EA8/DL1AB"];
const TEXTS: [&str; 7] = [
    "HELLO, GOOD COPY HERE. RIG IS AN SDR AND THE ANTENNA A DIPOLE AT 10 METERS",
    "SNR?",
    "MSG MEET ON 40M AT 1900Z",
    "THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG 0123456789",
    "GRID?",
    "NAME IS JOHN NEAR LONDON 73",
    "ACK",
];

/// To whom, what.
const SAY: [(&str, &str); 40] = [
    ("", "CQ CQ CQ"),
    ("", "HEARTBEAT"),
    ("K1ABC", "SNR?"),
    ("W9XYZ", "SNR -07"),
    ("F/G4ABC", "GRID?"),
    ("K1ABC", "GRID FN42AB"),
    ("K1ABC", "HEARING?"),
    ("W9XYZ", "HEARING K1ABC G4ABC"),
    ("K1ABC", "INFO?"),
    ("G4ABC", "INFO HL2 5W DIPOLE AT 10M"),
    ("K1ABC", "STATUS?"),
    ("DL1ABC", "STATUS IN THE SHACK TILL 20Z"),
    ("K1ABC", "ACK"),
    ("K1ABC", "NACK"),
    ("G4ABC", "MSG MEET ON 40M AT 1900Z"),
    ("EA8/DL1AB", "MSG CALL ME ON 0123 456789"),
    ("JA1XYZ", "MSG TO:VK3ABC HELLO FROM THE NORTH"),
    ("K1ABC", "> G4ABC MSG PLEASE PASS THIS ON"),
    ("K1ABC", "QUERY MSGS"),
    ("K1ABC", "QUERY CALL G4ABC?"),
    ("K1ABC", "HEARTBEAT SNR -12"),
    ("K1ABC", "HW CPY?"),
    ("K1ABC", "RR"),
    ("K1ABC", "QSL?"),
    ("K1ABC", "FB"),
    ("K1ABC", "73"),
    ("K1ABC", "SK"),
    ("K1ABC", "YES"),
    ("K1ABC", "NO"),
    ("K1ABC", "AGN?"),
    ("@ALLCALL", "GOOD EVENING TO ALL"),
    ("@SOTA", "ON THE SUMMIT IN 10 MINUTES"),
    ("K1ABC", "HELLO, GOOD COPY HERE. RIG IS AN SDR AND THE ANTENNA A DIPOLE AT 10 METERS"),
    ("W9XYZ", "THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG 0123456789"),
    ("G4ABC", "PUNCTUATION: (A) B+C=D; E/F? \"G\" #1 $5 100% & @HOME, X@Y.COM!"),
    ("F/G4ABC", "ZQXJ KVWZ QQQ XYZZY 8J7H3K2L"),
    ("K1ABC", "PRIVET CAFE"),
    ("K1ABC", "A"),
    ("W9XYZ", "TNX FER THE QSO ES 73 DE G4ABC"),
    (
        "K1ABC",
        "THIS IS A LONG ONE THAT GOES ON FOR A GOOD MANY FRAMES SO THAT THE COUNTING, THE FLAGS AND THE JOINING ARE ALL SEEN TO WORK OVER MORE THAN A MINUTE OR TWO WITH NOTHING LOST ON THE WAY 1 2 3 4 5 6 7 8 9 10",
    ),
];

fn generate(a: &[String]) {
    let (set, v, periods) = (a[0].as_str(), a[2].parse::<f64>().unwrap(), a[3].parse::<usize>().unwrap());
    let all = [Speed::Normal, Speed::Fast, Speed::Turbo, Speed::Slow];
    let speeds: Vec<Speed> = if a[1] == "all" { all.into() } else { vec![Speed::from_id(&a[1]).unwrap()] };
    let long = speeds.iter().map(|s| s.period_s()).max().unwrap() as usize;
    let seconds = (periods * long).next_multiple_of(60);
    let mut air = Air { x: vec![0.0; seconds * RATE as usize], truth: String::new(), r: Rng(a[4].parse().unwrap()) };
    for _ in 0..20 {
        air.r.next();
    }
    if set == "talk" {
        for i in 0..v as usize {
            let me = CALLS[i % CALLS.len()];
            let (hz, dt) = (500.0 + 2_000.0 * i as f64 / v, air.r.between(-0.4, 0.4));
            let mut at = 0.0;
            while at < seconds as f64 {
                let (speed, to, text) = (air.r.of(&all), air.r.of(&CALLS), air.r.of(&TEXTS));
                let p = speed.period_s() as f64;
                at = (at / p).ceil() * p;
                let frames = pack::build(pack::Me { call: me, grid: "JO22" }, to, text, true, speed == Speed::Normal);
                for f in frames {
                    let db = well(speed) + air.r.between(0.0, 8.0);
                    let (keyed, drift, fade) = (false, 0.0, 0.0);
                    air.put(Put { at, dt, hz, db, speed, text: f.text, kind: f.kind, keyed, drift, fade });
                    at += p;
                }
                at += air.r.between(5.0, 60.0);
            }
        }
    }
    if set == "say" {
        let (mut free, mut said) = ([0usize; 9], String::new());
        for (i, (to, text)) in SAY.iter().enumerate() {
            let (s, me) = (speeds[i % speeds.len()], CALLS[[0, 1, 2, 6][i % 4]]);
            let to = if *to == me { &"VK3ABC" } else { to };
            let grid = if i % 3 == 0 { "FN42" } else { "" };
            let frames =
                pack::build(pack::Me { call: me, grid }, to, &pack::sendable(text).0, true, s == Speed::Normal);
            let lane = (0..free.len()).min_by_key(|l| free[*l]).unwrap();
            let (hz, dt) = (300.0 + 280.0 * lane as f64, air.r.between(-0.2, 0.3));
            let p = s.period_s() as usize;
            writeln!(said, "{}\t{me}\t{to}\t{text}", free[lane] * p).unwrap();
            for f in frames {
                let (keyed, drift, fade, db) = (false, 0.0, 0.0, well(s) + v);
                let at = (free[lane] * p) as f64;
                assert!(at < seconds as f64, "too few periods for all of it");
                air.put(Put { at, dt, hz, db, speed: s, text: f.text, kind: f.kind, keyed, drift, fade });
                free[lane] += 1;
            }
            free[lane] += 2;
        }
        std::fs::write(format!("{}.said", a[5]), said).unwrap();
    }
    for s in speeds {
        let width = 8.0 * s.tone_spacing();
        let p = s.period_s() as f64;
        for k in 0..seconds / s.period_s() as usize {
            let at = k as f64 * p;
            let one = |air: &mut Air, hz: f64, db: f64, dt: f64| {
                let (text, kind) = air.frame();
                let drift = if set == "drift" { v } else { 0.0 };
                let fade = if set == "fade" { v / 10.0 } else { 0.0 };
                air.put(Put { at, dt, hz, db, speed: s, text, kind, keyed: set == "fsk", drift, fade });
            };
            // (across the band, never closer than twice a signal's width)
            let across = |air: &mut Air, f: &mut dyn FnMut(&mut Air, f64)| {
                let mut hz = 400.0;
                while hz + 2.0 * width < 2_700.0 {
                    let at = hz + air.r.next() * width * 0.4;
                    f(air, at);
                    hz += width * 2.0f64.max(250.0 / width);
                }
            };
            let dt = air.r.between(-0.5, 0.5);
            match set {
                "noise" | "talk" | "say" => {}
                "snr" | "fsk" => across(&mut air, &mut |air, hz| {
                    let dt = air.r.between(-0.5, 0.5);
                    one(air, hz, v, dt)
                }),
                "clock" => across(&mut air, &mut |air, hz| one(air, hz, well(s), v / 10.0)),
                "drift" => across(&mut air, &mut |air, hz| one(air, hz, well(s), dt)),
                "fade" => across(&mut air, &mut |air, hz| one(air, hz, well(s) + 3.0, dt)),
                "clip" => across(&mut air, &mut |air, hz| one(air, hz, well(s) + 20.0, dt)),
                "dc" => across(&mut air, &mut |air, hz| one(air, hz, well(s), dt)),
                "edge" => one(&mut air, v, well(s), dt),
                "pair" => across(&mut air, &mut |air, hz| {
                    let (d1, d2) = (air.r.between(-0.5, 0.5), air.r.between(-0.5, 0.5));
                    one(air, hz, 0.0, d1);
                    one(air, hz, -v, d2)
                }),
                "near" => across(&mut air, &mut |air, hz| {
                    let (d1, d2) = (air.r.between(-0.5, 0.5), air.r.between(-0.5, 0.5));
                    one(air, hz, 0.0, d1);
                    one(air, hz + v, -3.0, d2)
                }),
                "loud" => {
                    one(&mut air, 1_200.0, well(s) + 50.0, 0.0);
                    one(&mut air, 1_200.0 + v, well(s) + 3.0, dt)
                }
                "crowd" => {
                    for _ in 0..v as usize {
                        let (hz, db, dt) =
                            (air.r.between(200.0, 2_800.0), well(s) + air.r.between(-5.0, 25.0), air.r.gauss() * 0.3);
                        one(&mut air, hz, db, dt);
                    }
                }
                s => panic!("no set {s:?}"),
            }
        }
    }
    let mut wav = Vec::with_capacity(44 + air.x.len() * 2);
    let bytes = air.x.len() as u32 * 2;
    wav.extend(b"RIFF");
    wav.extend((36 + bytes).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend([16, 0, 0, 0, 1, 0, 1, 0]);
    wav.extend((RATE as u32).to_le_bytes());
    wav.extend((RATE as u32 * 2).to_le_bytes());
    wav.extend([2, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend(bytes.to_le_bytes());
    let gain = if set == "clip" { 32_768.0 / 6.0 / NOISE * 10f64.powf(v / 20.0) } else { 1.0 };
    let dc = if set == "dc" { v * 32.768 } else { 0.0 };
    let peak = if set == "loud" { 0.25 } else { 1.0 };
    for s in air.x {
        let y = (s as f64 + air.r.gauss() * NOISE) * gain * peak + dc;
        wav.extend((y.round().clamp(-32768.0, 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(format!("{}.wav", a[5]), wav).unwrap();
    std::fs::write(format!("{}.txt", a[5]), air.truth).unwrap();
}

fn score(truth: &str, outs: &[String]) {
    let truth = std::fs::read_to_string(truth).unwrap();
    // (a frame sent twice at once counts once: they're random, but "talk"'s aren't)
    let sent: Vec<(&str, &str)> =
        truth.lines().map(|l| l.split('\t').collect::<Vec<_>>()).map(|f| (f[5], f[6])).collect();
    let known: HashSet<_> = sent.iter().copied().collect();
    print!("{}", sent.len());
    for o in outs {
        let text = String::from_utf8_lossy(&std::fs::read(o).unwrap()).into_owned();
        let mut got: HashMap<(&str, &str), u32> = HashMap::new();
        for l in text.lines().filter(|l| l.starts_with("DT\t")) {
            let find = |k: &str| {
                l.split('\t').find_map(|f| f.strip_prefix(k)).unwrap_or("").trim_start_matches('=').trim_matches('"')
            };
            *got.entry((find("frame="), find("bits="))).or_default() += 1;
        }
        let have = sent.iter().filter(|s| got.contains_key(s)).count();
        print!("\t{have}\t{}", got.keys().filter(|k| !known.contains(*k)).count());
    }
    println!();
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a[0] == "score" { score(&a[1], &a[2..]) } else { generate(&a) }
}
