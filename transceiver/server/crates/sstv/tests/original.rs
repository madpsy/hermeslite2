//! The port against the original, bit for bit. Every case here was run through SSTV Next's own code (the harness in
//! tests/original, built without fused multiply-adds) and its output kept in tests/original/expected.txt: the
//! encoder's samples, a fitted picture, the FSK ID, both discriminators' streams and the tone rows, and every picture
//! the receiver finds in a recording with all it measured (where the picture starts, its header, the syncs fitted,
//! the line period, the clock error, where it ends, the mistuning, the S/N, each line's S/N) and its pixels.
//! Floating-point values are compared as raw bits and samples and pixels as FNV-1a hashes.
//!
//! To make expected.txt again (after a change to the cases, or to the original), see tests/original/gen.sh.

use sstv::image::Image;
use sstv::modes::{self, Mode};
use sstv::rx::{self, Found, Signal};
use sstv::tx::{self, TxOpts};
use std::collections::BTreeMap;
use std::path::PathBuf;

fn fnv(b: &[u8]) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for &x in b {
        h ^= x as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn fnv_f32(x: &[f32]) -> u64 {
    fnv(&x.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>())
}

/// The harness's test picture: gradients, a chequerboard and a white box.
fn testpic(w: usize, h: usize) -> Image {
    let mut im = Image::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let p = &mut im.px[(y * w + x) * 3..(y * w + x) * 3 + 3];
            p[0] = (x * 255 / (w - 1)) as u8;
            p[1] = (y * 255 / (h - 1)) as u8;
            p[2] = if ((x / 16 + y / 16) & 1) != 0 { 230 } else { 25 };
            if x > w / 3 && x < w / 2 && y > h / 3 && y < h / 2 {
                p.copy_from_slice(&[255, 255, 255]);
            }
        }
    }
    im
}

fn mode(id: &str) -> &'static Mode {
    modes::by_id(id).unwrap_or_else(|| panic!("no mode {id}"))
}

/// One encoder run: the harness's `enc` arguments.
struct Enc {
    mode: &'static str,
    fs: f64,
    ppm: f64,
    foff: f64,
    snr: f64,
    w: usize,
    h: usize,
}

impl Enc {
    fn args(&self) -> String {
        format!("{} {} {} {} {} {} {}", self.mode, self.fs, self.ppm, self.foff, self.snr, self.w, self.h)
    }
    fn run(&self) -> Vec<f32> {
        let o =
            TxOpts { fs: self.fs, clock_ppm: self.ppm, freq_offset: self.foff, snr_db: self.snr, ..TxOpts::default() };
        tx::encode(mode(self.mode), &testpic(self.w, self.h), &o)
    }
}

const fn enc(mode: &'static str, fs: f64, ppm: f64, foff: f64, snr: f64, w: usize, h: usize) -> Enc {
    Enc { mode, fs, ppm, foff, snr, w, h }
}

/// What a recording to decode is made of.
enum Part {
    Enc(Enc),
    /// The samples from this time on (s): a picture whose header was missed.
    From(Enc, f64),
    /// A burst of 1700 Hz over [a, b) s, as QRM over the header.
    Burst(Enc, f64, f64),
    /// One recording after another.
    Cat(Vec<Part>),
    /// The first recording's samples before this time (s), the second's from it: one header, another picture.
    Splice(Enc, Enc, f64),
    /// The samples before this time (s): the recording ends during the picture.
    Until(Enc, f64),
    /// Silence (fs, s).
    Silence(f64, f64),
    /// An FSK ID (call, fs, lead tone).
    Fsk(&'static str, f64, f64),
    /// Noise added (SNR in 3 kHz for a peak of 0.5, seed).
    Noisy(Box<Part>, f64, u32),
    /// Silence over [a, b) s: the signal fades out and comes back.
    Fade(Enc, f64, f64),
}

impl Part {
    fn samples(&self) -> Vec<f32> {
        match self {
            Part::Enc(e) => e.run(),
            Part::From(e, t) => {
                let x = e.run();
                x[(t * e.fs) as usize..].to_vec()
            }
            Part::Burst(e, a, b) => {
                let mut x = e.run();
                let (i0, i1) = ((a * e.fs) as usize, (b * e.fs) as usize);
                for (k, v) in x[i0..i1].iter_mut().enumerate() {
                    *v = (0.5 * (2.0 * std::f64::consts::PI * 1700.0 * k as f64 / e.fs).sin()) as f32;
                }
                x
            }
            Part::Cat(v) => v.iter().flat_map(|p| p.samples()).collect(),
            Part::Splice(a, b, t) => {
                let i = (t * a.fs) as usize;
                a.run()[..i].iter().chain(&b.run()[i..]).copied().collect()
            }
            Part::Until(e, t) => {
                let x = e.run();
                x[..(t * e.fs) as usize].to_vec()
            }
            Part::Silence(fs, t) => vec![0.0; (fs * t) as usize],
            Part::Fsk(call, fs, lead) => sstv::fskid::tx(call, *fs, *lead),
            Part::Fade(e, a, b) => {
                let mut x = e.run();
                x[(a * e.fs) as usize..(b * e.fs) as usize].fill(0.0);
                x
            }
            Part::Noisy(p, snr, seed) => {
                let mut x = p.samples();
                tx::add_noise(&mut x, 0.5, *snr, p.fs(), *seed);
                x
            }
        }
    }
    fn fs(&self) -> f64 {
        match self {
            Part::Enc(e)
            | Part::From(e, _)
            | Part::Burst(e, _, _)
            | Part::Splice(e, _, _)
            | Part::Until(e, _)
            | Part::Fade(e, _, _) => e.fs,
            Part::Cat(v) => v[0].fs(),
            Part::Silence(fs, _) | Part::Fsk(_, fs, _) => *fs,
            Part::Noisy(p, _, _) => p.fs(),
        }
    }
}

/// A recording to decode: its parts, a mode asked for ("-": none), noise removal.
struct Dec {
    key: &'static str,
    part: Part,
    forced: &'static str,
    nr: bool,
}

fn encoder_cases() -> Vec<(String, Enc)> {
    let mut v: Vec<(String, Enc)> = modes::MODES
        .iter()
        .map(|m| (format!("enc-{}", m.id), enc(m.id, 11025.0, 0.0, 0.0, -1000.0, m.width, m.height)))
        .collect();
    // (resized pictures, other rates, clock error, mistuning, noise)
    v.push(("enc-s1-48k-resize-slant".into(), enc("s1", 48000.0, 120.0, 35.0, -1000.0, 640, 480)));
    v.push(("enc-pd120-12k-noise".into(), enc("pd120", 12000.0, -80.0, -20.0, 15.0, 500, 400)));
    v.push(("enc-r36-44k1-noise".into(), enc("r36", 44100.0, 0.0, 0.0, 5.0, 320, 240)));
    v.push(("enc-mp73n-noise".into(), enc("mp73n", 11025.0, 0.0, 0.0, 10.0, 160, 128)));
    v
}

fn fit_cases() -> Vec<(String, [usize; 4])> {
    [
        [1000, 700, 320, 256],
        [300, 200, 640, 496],
        [320, 256, 320, 256],
        [2000, 500, 320, 240],
        [97, 1201, 160, 120],
        [1280, 1024, 320, 256],
    ]
    .iter()
    .map(|c| (format!("fit-{}x{}-{}x{}", c[0], c[1], c[2], c[3]), *c))
    .collect()
}

fn fsk_cases() -> Vec<(String, &'static str, f64, f64)> {
    vec![
        ("fsk-11k".into(), "g4abc/p", 11025.0, 1500.0),
        ("fsk-48k-narrow".into(), "VK2XYZ-1", 48000.0, 1900.0),
        ("fsk-long".into(), "DL1ABCDEFGHIJK", 12000.0, 1500.0),
    ]
}

fn decode_cases() -> Vec<Dec> {
    use Part::*;
    let d = |key, part, forced, nr| Dec { key, part, forced, nr };
    vec![
        d("dec-m1-clean", Enc(enc("m1", 11025.0, 0.0, 0.0, -1000.0, 320, 256)), "-", true),
        d("dec-s1-slant", Enc(enc("s1", 11025.0, 150.0, 45.0, 20.0, 320, 256)), "-", true),
        d("dec-s1-noisy-nr", Enc(enc("s1", 11025.0, -40.0, 0.0, 8.0, 320, 256)), "-", true),
        d("dec-s1-noisy-raw", Enc(enc("s1", 11025.0, -40.0, 0.0, 8.0, 320, 256)), "-", false),
        d("dec-pd90-48k", Enc(enc("pd90", 48000.0, -60.0, -30.0, 25.0, 320, 256)), "-", true),
        d("dec-pd120", Enc(enc("pd120", 11025.0, 20.0, 10.0, 30.0, 640, 496)), "-", true),
        d("dec-r36-weak", Enc(enc("r36", 11025.0, 0.0, 0.0, 4.0, 320, 240)), "-", true),
        d("dec-r72", Enc(enc("r72", 12000.0, 0.0, 0.0, 15.0, 320, 240)), "-", true),
        d("dec-sc60-slant", Enc(enc("sc60", 11025.0, 300.0, 0.0, 18.0, 320, 256)), "-", true),
        d("dec-p3", Enc(enc("p3", 11025.0, 0.0, 0.0, 30.0, 640, 496)), "-", true),
        d("dec-bw12", Enc(enc("bw12", 11025.0, 0.0, 0.0, 20.0, 160, 120)), "-", true),
        d("dec-fax480", Enc(enc("fax480", 11025.0, 0.0, 0.0, -1000.0, 512, 480)), "-", true),
        d("dec-mp73n", Enc(enc("mp73n", 11025.0, 0.0, 25.0, 12.0, 320, 256)), "-", true),
        d("dec-mc110n", Enc(enc("mc110n", 11025.0, 0.0, 0.0, 20.0, 320, 256)), "-", true),
        // (no header: recognised from the sync pulses, or the mode asked for)
        d("dec-m2-auto", From(enc("m2", 11025.0, 0.0, 0.0, 20.0, 320, 256), 1.5), "-", true),
        d("dec-s2-forced", From(enc("s2", 11025.0, 0.0, 0.0, 20.0, 320, 256), 1.5), "s2", true),
        d("dec-r36-auto", From(enc("r36", 11025.0, 0.0, 0.0, 20.0, 320, 240), 1.3), "-", true),
        d("dec-mc110n-auto", From(enc("mc110n", 11025.0, 0.0, 0.0, 25.0, 320, 256), 2.0), "-", true),
        // (QRM over the VIS's data bits: the mode from the sync pulses)
        d("dec-m1-burst", Burst(enc("m1", 11025.0, 0.0, 0.0, 20.0, 320, 256), 1.2, 1.29), "-", true),
        d("dec-s1-burst-all", Burst(enc("s1", 11025.0, 0.0, 0.0, 25.0, 320, 256), 1.17, 1.38), "-", true),
        // (two pictures one after the other)
        d(
            "dec-m4-then-r36",
            Cat(vec![
                Enc(enc("m4", 11025.0, 0.0, 0.0, 25.0, 320, 128)),
                Enc(enc("r36", 11025.0, 0.0, 0.0, 25.0, 320, 240)),
            ]),
            "-",
            true,
        ),
        // (too weak for the discriminator's VIS: the tone rows')
        d("dec-r36-0db", Enc(enc("r36", 11025.0, 0.0, 0.0, 0.0, 320, 240)), "-", true),
        d("dec-s1-minus3db", Enc(enc("s1", 11025.0, 0.0, 15.0, -3.0, 320, 256)), "-", true),
        // (a VIS two bits away from the picture's (M4's for an M1 picture): it passes the parity, the syncs correct it)
        d(
            "dec-m1-under-m4-vis",
            Splice(enc("m4", 11025.0, 0.0, 0.0, 25.0, 320, 128), enc("m1", 11025.0, 0.0, 0.0, 25.0, 320, 256), 1.41),
            "-",
            true,
        ),
        // (QRM over a narrow header's mode byte)
        d("dec-mp73n-burst", Burst(enc("mp73n", 11025.0, 0.0, 0.0, 25.0, 320, 256), 1.2, 1.3), "-", true),
        d("dec-silence", Silence(11025.0, 5.0), "-", true),
        d("dec-noise", Noisy(Box::new(Silence(11025.0, 20.0)), 10.0, 7), "-", true),
        d("dec-s1-mistuned", Enc(enc("s1", 11025.0, 0.0, 180.0, 20.0, 320, 256)), "-", true),
        d("dec-mc140n-mistuned", Enc(enc("mc140n", 11025.0, 0.0, -90.0, 20.0, 320, 256)), "-", true),
        // (the recording ends during the picture)
        d("dec-m1-cut", Until(enc("m1", 11025.0, 0.0, 0.0, 20.0, 320, 256), 60.0), "-", true),
        d("dec-pd50-cut-nr", Until(enc("pd50", 11025.0, 0.0, 0.0, 8.0, 320, 256), 30.0), "-", true),
        // (joined on Robot 36's odd line; Scottie, with its extra sync, without a VIS)
        d("dec-r36-auto-odd", From(enc("r36", 11025.0, 0.0, 0.0, 20.0, 320, 240), 1.45), "-", true),
        d("dec-s1-auto", From(enc("s1", 11025.0, 80.0, 20.0, 15.0, 320, 256), 1.5), "-", true),
        d("dec-pd120-auto-48k", From(enc("pd120", 48000.0, 0.0, 0.0, 20.0, 640, 496), 1.5), "-", true),
        // (another mode asked for than the one sent)
        d("dec-m1-forced-on-s1", Enc(enc("s1", 11025.0, 0.0, 0.0, 20.0, 320, 256)), "m1", true),
        // (a picture, its FSK ID, the next picture)
        d(
            "dec-sc120-fsk-m2",
            Cat(vec![
                Enc(enc("sc120", 11025.0, 0.0, 0.0, 25.0, 320, 256)),
                Fsk("G4ABC", 11025.0, 1500.0),
                Enc(enc("m2", 11025.0, 0.0, 0.0, 25.0, 320, 256)),
            ]),
            "-",
            true,
        ),
    ]
}

/// FSK IDs heard: (key, recording).
fn fskrx_cases() -> Vec<(&'static str, Part)> {
    use Part::*;
    vec![
        ("fskrx-clean", Cat(vec![Silence(11025.0, 0.5), Fsk("G4ABC/P", 11025.0, 1500.0), Silence(11025.0, 0.5)])),
        (
            "fskrx-after-picture",
            Noisy(
                Box::new(Cat(vec![
                    Enc(enc("m4", 11025.0, 0.0, 0.0, -1000.0, 320, 128)),
                    Fsk("VK2XYZ", 11025.0, 1500.0),
                    Silence(11025.0, 0.3),
                ])),
                15.0,
                3,
            ),
        ),
        (
            "fskrx-narrow-48k",
            Noisy(
                Box::new(Cat(vec![
                    Silence(48000.0, 0.2),
                    Fsk("DL1ABC", 48000.0, 1900.0),
                    Fsk("W1AW", 48000.0, 1500.0),
                ])),
                12.0,
                9,
            ),
        ),
        (
            "fskrx-weak",
            Noisy(
                Box::new(Cat(vec![Silence(12000.0, 0.2), Fsk("JA1XYZ", 12000.0, 1500.0), Silence(12000.0, 0.2)])),
                3.0,
                5,
            ),
        ),
        (
            "fskrx-invalid",
            Cat(vec![Silence(11025.0, 0.2), Fsk("HELLO", 11025.0, 1500.0), Fsk("TOOLONGCALLSIGN1", 11025.0, 1500.0)]),
        ),
    ]
}

/// The live receiver: a recording fed a chunk at a time, a mode asked for, noise removal, commands at times (s).
struct LiveCase {
    key: &'static str,
    part: Part,
    chunk: usize,
    force: &'static str,
    nr: bool,
    cmds: Vec<(&'static str, f64)>,
}

fn live_cases() -> Vec<LiveCase> {
    use Part::*;
    let c = |key, part, chunk, force, nr, cmds| LiveCase { key, part, chunk, force, nr, cmds };
    let noisy = |p: Part, snr: f64, seed: u32| Noisy(Box::new(p), snr, seed);
    vec![
        // (a picture, its FSK ID: the callsign goes with the picture)
        c(
            "live-m4-fsk",
            noisy(
                Cat(vec![
                    Silence(11025.0, 2.0),
                    Enc(enc("m4", 11025.0, 30.0, 12.0, -1000.0, 320, 128)),
                    Fsk("G4ABC", 11025.0, 1500.0),
                    Silence(11025.0, 3.0),
                ]),
                20.0,
                1,
            ),
            1024,
            "-",
            true,
            vec![],
        ),
        // (no VIS: recognised from the sync pulses)
        c(
            "live-s2-auto",
            Cat(vec![
                noisy(Silence(11025.0, 3.0), 10.0, 2),
                From(enc("s2", 11025.0, -70.0, 0.0, 18.0, 320, 256), 1.5),
                Silence(11025.0, 2.0),
            ]),
            441,
            "-",
            true,
            vec![],
        ),
        // (a fade of 12 s in the middle: the picture lost, then going on when it comes back)
        c(
            "live-m2-fade",
            noisy(
                Cat(vec![Fade(enc("m2", 11025.0, 0.0, 0.0, -1000.0, 320, 256), 25.0, 37.0), Silence(11025.0, 2.0)]),
                15.0,
                3,
            ),
            1024,
            "-",
            true,
            vec![],
        ),
        // (another station's VIS during a picture)
        c(
            "live-m1-then-sc60",
            noisy(
                Cat(vec![
                    Until(enc("m1", 11025.0, 0.0, 0.0, -1000.0, 320, 256), 40.0),
                    Enc(enc("sc60", 11025.0, 0.0, 0.0, -1000.0, 320, 256)),
                    Silence(11025.0, 2.0),
                ]),
                22.0,
                4,
            ),
            2048,
            "-",
            true,
            vec![],
        ),
        // (two pictures one after the other, and a mode asked for)
        c(
            "live-r36-pd50",
            noisy(
                Cat(vec![
                    Enc(enc("r36", 11025.0, 0.0, 0.0, -1000.0, 320, 240)),
                    Enc(enc("pd50", 11025.0, 0.0, 0.0, -1000.0, 320, 256)),
                    Silence(11025.0, 2.0),
                ]),
                20.0,
                5,
            ),
            1500,
            "-",
            false,
            vec![],
        ),
        c(
            "live-s2-forced",
            Cat(vec![
                noisy(Silence(11025.0, 2.0), 10.0, 6),
                From(enc("s2", 11025.0, 0.0, 0.0, 20.0, 320, 256), 1.5),
                Silence(11025.0, 2.0),
            ]),
            2048,
            "s2",
            true,
            vec![],
        ),
        c(
            "live-mp73n-48k",
            noisy(
                Cat(vec![
                    Silence(48000.0, 1.0),
                    Enc(enc("mp73n", 48000.0, 0.0, 20.0, -1000.0, 320, 256)),
                    Fsk("DL1ABC", 48000.0, 1900.0),
                    Silence(48000.0, 2.0),
                ]),
                14.0,
                7,
            ),
            4800,
            "-",
            true,
            vec![],
        ),
        // (stopped; a new stream; transmitting for a while)
        c(
            "live-m1-stop",
            noisy(Enc(enc("m1", 11025.0, 0.0, 0.0, -1000.0, 320, 256)), 20.0, 8),
            1024,
            "-",
            true,
            vec![("stop", 40.0)],
        ),
        c(
            "live-m1-reset",
            noisy(Enc(enc("m1", 11025.0, 0.0, 0.0, -1000.0, 320, 256)), 20.0, 9),
            1024,
            "-",
            true,
            vec![("reset", 50.0)],
        ),
        c(
            "live-r36-mute",
            noisy(
                Cat(vec![
                    Enc(enc("r36", 11025.0, 0.0, 0.0, -1000.0, 320, 240)),
                    Enc(enc("m4", 11025.0, 0.0, 0.0, -1000.0, 320, 128)),
                ]),
                20.0,
                10,
            ),
            1024,
            "-",
            true,
            vec![("mute", 20.0), ("unmute", 26.0)],
        ),
        // (QRM over the VIS; a VIS that says M4 over an M1 picture)
        c(
            "live-m1-burst",
            noisy(Burst(enc("m1", 11025.0, 0.0, 0.0, -1000.0, 320, 256), 1.2, 1.29), 20.0, 11),
            1024,
            "-",
            true,
            vec![],
        ),
        c(
            "live-m1-under-m4-vis",
            noisy(
                Splice(
                    enc("m4", 11025.0, 0.0, 0.0, -1000.0, 320, 128),
                    enc("m1", 11025.0, 0.0, 0.0, -1000.0, 320, 256),
                    1.41,
                ),
                20.0,
                12,
            ),
            1024,
            "-",
            true,
            vec![],
        ),
        // (75 s of noise first: the buffer trimmed while idle)
        c(
            "live-noise-then-r36",
            Cat(vec![
                noisy(Silence(11025.0, 75.0), 10.0, 13),
                noisy(Enc(enc("r36", 11025.0, 0.0, 0.0, -1000.0, 320, 240)), 15.0, 14),
            ]),
            2205,
            "-",
            true,
            vec![],
        ),
        // (weak)
        c(
            "live-r36-0db",
            noisy(
                Cat(vec![
                    Silence(11025.0, 1.0),
                    Enc(enc("r36", 11025.0, 0.0, -30.0, -1000.0, 320, 240)),
                    Silence(11025.0, 1.0),
                ]),
                0.0,
                15,
            ),
            1024,
            "-",
            true,
            vec![],
        ),
    ]
}

fn live_line(c: &LiveCase) -> String {
    use sstv::live::{Event, Live};
    let (x, fs) = (c.part.samples(), c.part.fs());
    let mut l = Live::new(fs);
    l.set_vis_wait(0.0); // (the original's way)
    l.set_force((c.force != "-").then(|| mode(c.force)));
    l.set_nr(c.nr);
    let mut log: Vec<String> = Vec::new();
    let mut pics: BTreeMap<u32, (bool, u64, String)> = BTreeMap::new();
    let mut seen = 0;
    let mut at = 0;
    while at < x.len() {
        let end = (at + c.chunk).min(x.len());
        for &(cmd, t) in &c.cmds {
            let s = (t * fs) as usize;
            if s >= at && s < at + c.chunk {
                match cmd {
                    "stop" => l.stop(),
                    "reset" => l.reset(),
                    "mute" => l.mute(true),
                    "unmute" => l.mute(false),
                    _ => panic!("{cmd}"),
                }
            }
        }
        l.push(&x[at..end]);
        for e in l.take_events() {
            match e {
                Event::Message(m) => log.push(format!("msg {m}")),
                Event::Picture(p) => {
                    let h = fnv(&p.image.px);
                    log.push(format!("save {} {:016x} {}", if p.partial { "part" } else { "full" }, h, p.meta));
                    pics.insert(p.seq, (p.partial, h, p.meta));
                }
                Event::Call { call, picture: Some(s) } => {
                    let (partial, h, meta) = &pics[&s];
                    log.push(format!(
                        "save {} {:016x} {}",
                        if *partial { "part" } else { "full" },
                        h,
                        Live::meta_with_call(meta, &call)
                    ));
                }
                Event::Call { picture: None, .. } => {}
            }
        }
        let (g, img) = l.picture();
        if g != seen {
            seen = g;
            let st = l.status();
            log.push(format!(
                "img {} {:016x} {} {} {} {}/{} {} {:016x} {:016x} {:016x}",
                g,
                fnv(&img.expect("a picture").px),
                st.state as i32,
                st.mode.map_or("-", |m| m.id),
                st.vis,
                st.lines,
                st.lines_total,
                st.syncs,
                st.clock_ppm.to_bits(),
                st.offset.to_bits(),
                st.snr.to_bits()
            ));
        }
        at = end;
    }
    if let Ok(d) = std::env::var("SSTV_LIVE_LOG") {
        std::fs::write(PathBuf::from(d).join(format!("{}.log", c.key)), log.join("\n") + "\n").unwrap();
    }
    let all: String = log.iter().map(|l| format!("{l}\n")).collect();
    let mut out = format!("{} {:016x}", log.len(), fnv(all.as_bytes()));
    for l in log.iter().filter(|l| !l.starts_with("img ")) {
        out += " | ";
        out += l;
    }
    out
}

fn fskrx_line(x: &[f32], fs: f64) -> String {
    let mut d = sstv::demod::FmDemod::new(fs);
    let mut r = sstv::fskid::Rx::new(fs);
    let heard: Vec<String> =
        x.iter().filter_map(|&s| r.process(d.process(s)).map(|c| format!("{c}@{}", r.samples()))).collect();
    if heard.is_empty() { "none".into() } else { heard.join(" ") }
}

fn fm_cases() -> Vec<(String, Enc)> {
    vec![
        ("fm-11k".into(), enc("m1", 11025.0, 0.0, 30.0, 10.0, 320, 256)),
        ("fm-48k".into(), enc("mp73n", 48000.0, 50.0, -15.0, 6.0, 320, 256)),
    ]
}

fn fm_line(x: &[f32], fs: f64) -> String {
    let s = Signal::new(x, fs);
    let tn = s.tn as usize;
    format!(
        "{:016x} {:016x} {:016x} {:016x} {} {:016x}",
        fnv_f32(&s.f),
        fnv_f32(&s.y),
        fnv_f32(&s.nf),
        fnv_f32(&s.ny),
        s.tn,
        fnv_f32(&s.t[..tn * sstv::tones::NB])
    )
}

fn dec_line(x: &[f32], fs: f64, forced: &str, nr: bool) -> String {
    let forced = (forced != "-").then(|| mode(forced));
    let r = rx::decode_recording(x, fs, forced, if nr { rx::NR } else { 0 });
    if r.is_empty() {
        return "none".into();
    }
    r.iter()
        .map(|d| {
            let how = match d.how {
                Found::Vis => "vis",
                Found::VisFixed => "vis-fixed",
                Found::Sync => "sync",
                Found::Auto => "auto",
            };
            let v = d.vis.unwrap_or_default();
            let i = &d.info;
            let lq: String = i.lq.iter().map(|q| format!("{q:02x}")).collect();
            format!(
                "{} {} {:016x} {} {} {:016x} {:016x} {} {:016x} {:016x} {:016x} {} {:016x} {:016x} {} {} {:016x}",
                d.mode.id,
                how,
                d.t0.to_bits(),
                d.vis.is_some() as i32,
                if d.vis.is_some() { v.code } else { 0 },
                if d.vis.is_some() { v.offset } else { 0.0 }.to_bits(),
                if d.vis.is_some() { v.img_start } else { 0.0 }.to_bits(),
                i.syncs,
                i.line_ms.to_bits(),
                i.clock_ppm.to_bits(),
                i.end.to_bits(),
                i.last_sync,
                i.offset.to_bits(),
                i.snr.to_bits(),
                i.lq.len(),
                lq,
                fnv(&d.image.px)
            )
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/original")
}

fn expected() -> BTreeMap<String, String> {
    let text = std::fs::read_to_string(dir().join("expected.txt")).expect("tests/original/expected.txt");
    text.lines().filter_map(|l| l.split_once('\t')).map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// A real recording (Martin M1 off the air, 44.1 kHz mono 16-bit), where `SSTV_TEST_WAV` names it.
fn wav_path() -> Option<String> {
    std::env::var("SSTV_TEST_WAV").ok()
}

fn wav() -> Option<(Vec<f32>, f64)> {
    let path = wav_path()?;
    let b = std::fs::read(path).ok()?;
    // (a canonical header: fmt at 12, data at 36)
    let fs = u32::from_le_bytes(b[24..28].try_into().unwrap()) as f64;
    let mut p = 12;
    while &b[p..p + 4] != b"data" {
        p += 8 + u32::from_le_bytes(b[p + 4..p + 8].try_into().unwrap()) as usize;
    }
    let n = u32::from_le_bytes(b[p + 4..p + 8].try_into().unwrap()) as usize / 2;
    let x =
        (0..n).map(|i| (i16::from_le_bytes([b[p + 8 + 2 * i], b[p + 9 + 2 * i]]) as f64 / 32768.0) as f32).collect();
    Some((x, fs))
}

type Job = Box<dyn FnOnce() -> String + Send>;

/// Every case's output from the port, in the harness's format; `filter` picks the keys. The cases run in parallel.
fn port(filter: &dyn Fn(&str) -> bool) -> Vec<(String, String)> {
    let mut jobs: Vec<(String, Job)> = Vec::new();
    for (k, e) in encoder_cases() {
        jobs.push((
            k,
            Box::new(move || {
                let x = e.run();
                format!("{} {:016x}", x.len(), fnv_f32(&x))
            }),
        ));
    }
    for (k, c) in fit_cases() {
        jobs.push((k, Box::new(move || format!("{:016x}", fnv(&testpic(c[0], c[1]).fit(c[2], c[3]).px)))));
    }
    for (k, call, fs, lead) in fsk_cases() {
        jobs.push((
            k,
            Box::new(move || {
                let x = sstv::fskid::tx(call, fs, lead);
                format!("{} {:016x}", x.len(), fnv_f32(&x))
            }),
        ));
    }
    for (k, e) in fm_cases() {
        jobs.push((k, Box::new(move || fm_line(&e.run(), e.fs))));
    }
    for (k, p) in fskrx_cases() {
        jobs.push((k.to_string(), Box::new(move || fskrx_line(&p.samples(), p.fs()))));
    }
    for d in decode_cases() {
        jobs.push((d.key.to_string(), Box::new(move || dec_line(&d.part.samples(), d.part.fs(), d.forced, d.nr))));
    }
    for c in live_cases() {
        jobs.push((c.key.to_string(), Box::new(move || live_line(&c))));
    }
    if filter("dec-wav") || filter("fm-wav") {
        jobs.push(("dec-wav".into(), Box::new(|| wav().map_or(String::new(), |(x, fs)| dec_line(&x, fs, "-", true)))));
        jobs.push(("fm-wav".into(), Box::new(|| wav().map_or(String::new(), |(x, fs)| fm_line(&x, fs)))));
    }
    let wav_set = wav_path().is_some();
    let jobs: Vec<(String, Job)> =
        jobs.into_iter().filter(|(k, _)| filter(k) && (wav_set || !k.ends_with("-wav"))).collect();
    let n = jobs.len();
    let queue = std::sync::Mutex::new(jobs.into_iter().enumerate().collect::<Vec<_>>());
    let done = std::sync::Mutex::new(Vec::with_capacity(n));
    let threads = std::thread::available_parallelism().map_or(4, |p| p.get());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let Some((i, (k, job))) = queue.lock().unwrap().pop() else { break };
                    let v = job();
                    done.lock().unwrap().push((i, k, v));
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap();
    done.sort_by_key(|d| d.0);
    done.into_iter().map(|(_, k, v)| (k, v)).collect()
}

fn check(prefix: &str) {
    let exp = expected();
    let only = std::env::var("SSTV_CASE").ok();
    let got = port(&|k: &str| k.starts_with(prefix) && only.as_deref().is_none_or(|o| k.contains(o)));
    assert!(!got.is_empty(), "no cases for {prefix}");
    let mut bad = Vec::new();
    for (k, v) in &got {
        match exp.get(k) {
            Some(e) if e == v => {}
            Some(e) => bad.push(format!("{k}\n  original: {e}\n  port:     {v}")),
            None => bad.push(format!("{k}: not in expected.txt (run tests/original/gen.sh)")),
        }
    }
    assert!(bad.is_empty(), "{} of {} cases differ from the original:\n{}", bad.len(), got.len(), bad.join("\n"));
}

#[test]
fn the_encoder_gives_the_originals_samples() {
    check("enc-");
}

#[test]
fn a_fitted_picture_is_the_originals() {
    check("fit-");
}

#[test]
fn the_fsk_id_is_the_originals() {
    check("fsk-");
}

#[test]
fn the_discriminators_and_tone_rows_are_the_originals() {
    check("fm-");
}

#[test]
fn the_fsk_ids_heard_are_the_originals() {
    check("fskrx-");
}

#[test]
fn the_live_receivers_events_are_the_originals() {
    check("live-");
}

#[test]
fn every_picture_decoded_is_the_originals() {
    check("dec-");
}

/// Writes the cases for gen.sh: each key and the harness's arguments (recordings to decode as raw f32 files beside
/// it), into the folder `SSTV_CASES` names.
#[test]
#[ignore]
fn write_cases() {
    let Ok(d) = std::env::var("SSTV_CASES") else { return };
    let d = PathBuf::from(d);
    std::fs::create_dir_all(&d).unwrap();
    let raw = |name: &str, x: &[f32]| {
        let p = d.join(format!("{name}.f32"));
        std::fs::write(&p, x.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
        p.display().to_string()
    };
    let mut lines = Vec::new();
    for (k, e) in encoder_cases() {
        lines.push(format!("{k}\tenc {}", e.args()));
    }
    for (k, c) in fit_cases() {
        lines.push(format!("{k}\tfit {} {} {} {}", c[0], c[1], c[2], c[3]));
    }
    for (k, call, fs, lead) in fsk_cases() {
        lines.push(format!("{k}\tfsk {call} {fs} {lead}"));
    }
    for (k, e) in fm_cases() {
        lines.push(format!("{k}\tfm {} {}", raw(&k, &e.run()), e.fs));
    }
    for (k, p) in fskrx_cases() {
        lines.push(format!("{k}\tfskrx {} {}", raw(k, &p.samples()), p.fs()));
    }
    for c in decode_cases() {
        lines.push(format!(
            "{}\tdec {} {} {} {}",
            c.key,
            raw(c.key, &c.part.samples()),
            c.part.fs(),
            c.forced,
            c.nr as i32
        ));
    }
    for c in live_cases() {
        let cmds: String = c.cmds.iter().map(|(k, t)| format!(" {k}@{}", (t * c.part.fs()) as usize)).collect();
        lines.push(format!(
            "{}\tlive {} {} {} {} {}{cmds}",
            c.key,
            raw(c.key, &c.part.samples()),
            c.part.fs(),
            c.chunk,
            c.force,
            c.nr as i32
        ));
    }
    if let Some((x, fs)) = wav() {
        let p = raw("wav", &x);
        lines.push(format!("dec-wav\tdec {p} {fs} - 1"));
        lines.push(format!("fm-wav\tfm {p} {fs}"));
    }
    std::fs::write(d.join("cases.txt"), lines.join("\n") + "\n").unwrap();
}
