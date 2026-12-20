//! The canceller's tests. What matters:
//!
//! - it is the reference, bit for bit: synthetic radars through both, every output sample and every reading the
//!   same (the reference's figures below were made by `othr.cpp` built natively with `-ffp-contract=off`, as its own
//!   build does, from these very inputs; `OTHR_REF_DIR` runs any capture against the reference's output too);
//! - with no radar it is a delay and nothing else;
//! - it finds a radar and takes it out, in audio and in IQ, several at once in IQ, and lets go.

use super::*;

/// mulberry32, as the reference's tests use (an LCG in doubles falls into a short cycle: noise that repeats, which
/// this stage, correctly, locks on to).
struct Rng(u32);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6D2B79F5);
        let s = self.0;
        let mut z = (s ^ (s >> 15)).wrapping_mul(1 | s);
        z = (z.wrapping_add((z ^ (z >> 7)).wrapping_mul(61 | z))) ^ z;
        (z ^ (z >> 14)) as f64 / 2147483648.0 - 1.0
    }
}

/// Band-limited noise with a syllable's movement: in the voice band, and it never repeats.
fn voice(rng: &mut Rng, n: usize, amp: f64, rate: f64) -> Vec<f64> {
    let (mut lp, mut hp, mut prev) = (0.0, 0.0, 0.0);
    (0..n)
        .map(|i| {
            let w = rng.next();
            lp += 0.55 * (w - lp);
            hp = 0.9 * (hp + lp - prev);
            prev = lp;
            amp * hp * (0.35 + (2.0 * std::f64::consts::PI * 2.3 * i as f64 / rate).sin().abs())
        })
        .collect()
}

/// A linear sweep from `f0` across `span` Hz, `rate` times a second, starting again exactly where it started: an FMCW
/// radar. Complex (an IQ stream's view of it); the real part is how SSB audio hears it.
#[allow(clippy::too_many_arguments)]
fn radar(n: usize, fs: f64, rate: f64, f0: f64, span: f64, amp: f64, from: usize, to: usize) -> Vec<(f64, f64)> {
    let t = 1.0 / rate;
    (0..n)
        .map(|i| {
            if i < from || i >= to {
                return (0.0, 0.0);
            }
            let u = ((i as f64 / fs) % t) / t;
            let ph = 2.0 * std::f64::consts::PI * (f0 * u * t + 0.5 * span * u * u * t) + 0.4;
            (amp * ph.cos(), amp * ph.sin())
        })
        .collect()
}

/// Complex noise (white).
fn cnoise(rng: &mut Rng, n: usize, amp: f64) -> Vec<(f64, f64)> {
    (0..n).map(|_| (amp * rng.next(), amp * rng.next())).collect()
}

fn fnv(bits: impl IntoIterator<Item = f32>) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for v in bits {
        for b in v.to_bits().to_le_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    h
}

/// A case run through both: its input, as the reference's harness reads it (f32, I then Q for IQ).
struct Case {
    name: &'static str,
    iq: bool,
    rate: f32,
    block: usize,
    passes: i32,
    reset_at: Option<usize>,
    makeup: bool,
    input: Vec<f32>,
}

/// The run: output (interleaved for IQ) and one status line per block, in the harness's format.
fn run(c: &Case) -> (Vec<f32>, Vec<String>) {
    let mut o = Othr::with(c.rate, c.iq, 0.2, 1, 8, c.passes);
    o.set_makeup(c.makeup);
    let ch = if c.iq { 2 } else { 1 };
    let n = c.input.len() / ch;
    let (mut out, mut log) = (Vec::with_capacity(c.input.len()), Vec::new());
    let mut pos = 0;
    let mut reset_done = false;
    while pos < n {
        let k = (n - pos).min(c.block);
        if !reset_done && c.reset_at.is_some_and(|r| pos >= r) {
            o.reset();
            reset_done = true;
        }
        if c.iq {
            let i: Vec<f32> = (0..k).map(|j| c.input[2 * (pos + j)]).collect();
            let q: Vec<f32> = (0..k).map(|j| c.input[2 * (pos + j) + 1]).collect();
            let (mut oi, mut oq) = (vec![0f32; k], vec![0f32; k]);
            o.process_iq(&i, &q, &mut oi, &mut oq);
            for j in 0..k {
                out.push(oi[j]);
                out.push(oq[j]);
            }
        } else {
            let mut y = vec![0f32; k];
            o.process_audio(&c.input[pos..pos + k], &mut y);
            out.extend_from_slice(&y);
        }
        pos += k;
        log.push(status(&o, pos));
    }
    (out, log)
}

/// One status line, as the harness prints it (C's %g and %.9g).
fn status(o: &Othr, pos: usize) -> String {
    let rs = o.radars();
    let (pin, pout) = o.powers();
    let mut s = format!(
        "{pos} lat={} locked={} rate={} score={} pin={} pout={} gain={} locks={} radars={}",
        g(o.latency() as f32, 6),
        g(if rs.is_empty() { 0.0 } else { 1.0 }, 6),
        g(rs.first().map_or(0.0, |r| r.rate_hz), 9),
        g(o.score(), 9),
        g(pin, 9),
        g(pout, 9),
        g(o.makeup_gain(), 9),
        g(o.locks() as f32, 6),
        g(rs.len() as f32, 6),
    );
    for r in &rs {
        s += &format!(
            " [{} {} {} {} {}]",
            g(r.rate_hz, 9),
            g(r.score, 9),
            g(r.locked_s, 9),
            g(r.centre_hz, 9),
            g(r.width_hz, 9)
        );
    }
    s
}

/// C's `%.{p}g` for a float.
fn g(v: f32, p: usize) -> String {
    let v = v as f64;
    if v == 0.0 {
        return if v.is_sign_negative() { "-0".into() } else { "0".into() };
    }
    let exp = v.abs().log10().floor() as i32;
    // (the exponent after rounding to p digits)
    let e = format!("{:.*e}", p - 1, v);
    let (mant, ex) = e.split_once('e').unwrap();
    let ex: i32 = ex.parse().unwrap();
    let _ = exp;
    if ex < -4 || ex >= p as i32 {
        let mant = trim(mant);
        format!("{mant}e{}{:02}", if ex < 0 { '-' } else { '+' }, ex.abs())
    } else {
        let decimals = (p as i32 - 1 - ex).max(0) as usize;
        trim(&format!("{v:.decimals$}")).to_string()
    }
}

fn trim(s: &str) -> &str {
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { s }
}

const AUDIO: f64 = 12_000.0;

fn interleave(v: &[(f64, f64)]) -> Vec<f32> {
    v.iter().flat_map(|&(i, q)| [i as f32, q as f32]).collect()
}

fn sum(a: &[(f64, f64)], b: &[(f64, f64)]) -> Vec<(f64, f64)> {
    a.iter().zip(b).map(|(x, y)| (x.0 + y.0, x.1 + y.1)).collect()
}

/// The synthetic cases, each also run through the reference (its figures in `REFERENCE`).
fn cases() -> Vec<Case> {
    let mut v = Vec::new();
    // Audio: a 40 Hz radar over voice from 1 s to 6 s of 12: found, taken out, let go.
    {
        let n = 12 * AUDIO as usize;
        let mut rng = Rng(11);
        let vo = voice(&mut rng, n, 0.2, AUDIO);
        let r = radar(n, AUDIO, 40.0, 300.0, 2400.0, 0.5, AUDIO as usize, 6 * AUDIO as usize);
        let input = vo.iter().zip(&r).map(|(a, b)| (a + b.0) as f32).collect();
        v.push(Case {
            name: "audio 40 Hz",
            iq: false,
            rate: 12000.0,
            block: 1024,
            passes: 2,
            reset_at: None,
            makeup: false,
            input,
        });
    }
    // Audio, one pass, make-up on, odd blocks, a radar whose sweep isn't a whole number of samples (37.3 a second),
    // and a retune half way through it.
    {
        let n = 8 * AUDIO as usize;
        let mut rng = Rng(5);
        let vo = voice(&mut rng, n, 0.15, AUDIO);
        let r = radar(n, AUDIO, 37.3, 500.0, 2000.0, 0.6, 0, n);
        let input = vo.iter().zip(&r).map(|(a, b)| (a + b.0) as f32).collect();
        v.push(Case {
            name: "audio fast",
            iq: false,
            rate: 12000.0,
            block: 700,
            passes: 1,
            reset_at: Some(5 * AUDIO as usize),
            makeup: true,
            input,
        });
    }
    // IQ at 48 kHz: two radars (40 Hz, 12 kHz wide below the centre; 50 Hz, 15 kHz wide above it) in noise, a
    // retune at 4 s of 6.
    {
        let fs = 48_000.0;
        let n = 6 * fs as usize;
        let mut rng = Rng(7);
        let a = radar(n, fs, 40.0, -19_000.0, 12_000.0, 0.3, (0.3 * fs) as usize, n);
        let b = radar(n, fs, 50.0, 3_000.0, 15_000.0, 0.25, 0, n);
        let input = interleave(&sum(&sum(&a, &b), &cnoise(&mut rng, n, 0.05)));
        v.push(Case {
            name: "iq 48k two radars",
            iq: true,
            rate: 48000.0,
            block: 1024,
            passes: 2,
            reset_at: Some(4 * fs as usize),
            makeup: false,
            input,
        });
    }
    // IQ at 96 kHz, one pass: a radar that stops at 2.5 s of 8.
    {
        let fs = 96_000.0;
        let n = 8 * fs as usize;
        let mut rng = Rng(3);
        let a = radar(n, fs, 40.0, 10_000.0, 14_000.0, 0.3, 0, (2.5 * fs) as usize);
        let input = interleave(&sum(&a, &cnoise(&mut rng, n, 0.04)));
        v.push(Case {
            name: "iq 96k fast",
            iq: true,
            rate: 96000.0,
            block: 2048,
            passes: 1,
            reset_at: None,
            makeup: false,
            input,
        });
    }
    // IQ at 12 kHz: narrower than any radar, one core on the whole stream.
    {
        let fs = 12_000.0;
        let n = 5 * fs as usize;
        let mut rng = Rng(9);
        let a = radar(n, fs, 50.0, -9_000.0, 18_000.0, 0.3, 0, n);
        let input = interleave(&sum(&a, &cnoise(&mut rng, n, 0.05)));
        v.push(Case {
            name: "iq 12k whole",
            iq: true,
            rate: 12000.0,
            block: 512,
            passes: 2,
            reset_at: None,
            makeup: false,
            input,
        });
    }
    v
}

/// Writes each case's input and `.case` line to `OTHR_DUMP` for the reference's harness.
#[test]
#[ignore]
fn dump_cases() {
    let Ok(dir) = std::env::var("OTHR_DUMP") else { return };
    for (k, c) in cases().iter().enumerate() {
        let bytes: Vec<u8> = c.input.iter().flat_map(|v| v.to_le_bytes()).collect();
        std::fs::write(format!("{dir}/case{k}.in.f32"), bytes).unwrap();
        let line = format!(
            "{} {} {} {} {} {}\n",
            if c.iq { "iq" } else { "audio" },
            c.rate,
            c.block,
            c.passes,
            c.reset_at.map_or(-1, |r| r as i64),
            c.makeup as i32
        );
        std::fs::write(format!("{dir}/case{k}.case"), line).unwrap();
    }
}

#[test]
#[allow(clippy::excessive_precision)]
fn g_formats_as_c_does() {
    assert_eq!(g(29459.0, 6), "29459");
    assert_eq!(g(40.0000534, 9), "40.0000534");
    assert_eq!(g(0.00471550366, 9), "0.00471550366");
    assert_eq!(g(1113.28125, 9), "1113.28125");
    assert_eq!(g(1.0, 9), "1");
    assert_eq!(g(1.5e-5, 9), "1.49999996e-05");
}

/// Every capture in `OTHR_REF_DIR` against the reference's output: `<name>.case` (`iq|audio rate block passes
/// reset_at makeup`), `<name>.in.f32`, and the harness's `<name>.out.f32` and `<name>.status.txt`.
#[test]
#[ignore]
fn captures_match_the_reference() {
    let Ok(dir) = std::env::var("OTHR_REF_DIR") else { return };
    let mut n = 0;
    for e in std::fs::read_dir(&dir).unwrap() {
        let p = e.unwrap().path();
        if p.extension().and_then(|x| x.to_str()) != Some("case") {
            continue;
        }
        let stem = p.with_extension("");
        let f: Vec<String> = std::fs::read_to_string(&p).unwrap().split_whitespace().map(String::from).collect();
        let read = |ext: &str| -> Vec<f32> {
            std::fs::read(format!("{}.{ext}", stem.display()))
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes(*c))
                .collect()
        };
        let reset: i64 = f[4].parse().unwrap();
        let c = Case {
            name: "capture",
            iq: f[0] == "iq",
            rate: f[1].parse().unwrap(),
            block: f[2].parse().unwrap(),
            passes: f[3].parse().unwrap(),
            reset_at: (reset >= 0).then_some(reset as usize),
            makeup: f[5] == "1",
            input: read("in.f32"),
        };
        let t0 = std::time::Instant::now();
        let (out, log) = run(&c);
        let el = t0.elapsed();
        let want = read("out.f32");
        assert_eq!(out.len(), want.len(), "{}", stem.display());
        let diff = out.iter().zip(&want).position(|(a, b)| a.to_bits() != b.to_bits());
        assert!(diff.is_none(), "{}: first difference at {:?}", stem.display(), diff);
        let wlog = std::fs::read_to_string(format!("{}.status.txt", stem.display())).unwrap();
        for (k, (a, b)) in log.iter().zip(wlog.lines()).enumerate() {
            assert_eq!(a, b, "{} block {k}", stem.display());
        }
        eprintln!("{}: identical ({} samples, {:.2?})", stem.display(), out.len() / if c.iq { 2 } else { 1 }, el);
        n += 1;
    }
    assert!(n > 0);
}

/// The reference's output for each of `cases()`: an FNV-1a hash of its samples (as f32, little-endian) and of its
/// status lines, from `othr.cpp`'s native build (`-ffp-contract=off`) run on `dump_cases`'s files.
const REFERENCE: [(u64, u64); 5] = [
    (0xff2cab109f69130b, 0x0f860e79ea026e5f),
    (0xf95b36e6d71a5e64, 0x4f69e3717f1eb3a8),
    (0x39f285ef86a3443b, 0x020e8cc273b87aa6),
    (0xbd57ce44176c144e, 0x59bbc040010c83eb),
    (0xe50b0d069a4f1c54, 0x3642887556022980),
];

fn fnv_bytes(b: &[u8]) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for &x in b {
        h ^= x as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

#[test]
fn every_case_is_the_reference_bit_for_bit() {
    for (c, &(out_h, log_h)) in cases().iter().zip(&REFERENCE) {
        let (out, log) = run(c);
        assert_eq!(fnv(out.iter().copied()), out_h, "{}: samples", c.name);
        let text: String = log.iter().map(|l| format!("{l}\n")).collect();
        assert_eq!(fnv_bytes(text.as_bytes()), log_h, "{}: readings", c.name);
    }
}

/// Output lined up with the input: the latency taken off.
fn aligned(o: &Othr, out: &[f32], ch: usize) -> Vec<f32> {
    out[o.latency() * ch..].to_vec()
}

fn power(v: &[f32]) -> f64 {
    v.iter().map(|&x| x as f64 * x as f64).sum::<f64>() / v.len().max(1) as f64
}

#[test]
fn with_no_radar_it_is_a_delay_exactly() {
    // Audio: voice and a steady tone.
    let n = 6 * AUDIO as usize;
    let mut rng = Rng(21);
    let x: Vec<f32> = voice(&mut rng, n, 0.2, AUDIO)
        .iter()
        .enumerate()
        .map(|(i, v)| (v + 0.05 * (2.0 * std::f64::consts::PI * 1000.0 * i as f64 / AUDIO).sin()) as f32)
        .collect();
    let mut o = Othr::audio(12000.0, Quality::Best);
    let mut y = vec![0f32; n];
    o.process_audio(&x, &mut y);
    let lat = o.latency();
    assert!(lat > 0 && y[..lat].iter().all(|&v| v == 0.0));
    assert_eq!(&y[lat..], &x[..n - lat]);
    assert_eq!(o.locks(), 0);
    // IQ: noise and a carrier.
    let fs = 48_000.0;
    let n = 4 * fs as usize;
    let mut rng = Rng(22);
    let v: Vec<(f64, f64)> = cnoise(&mut rng, n, 0.05)
        .iter()
        .enumerate()
        .map(|(i, &(a, b))| {
            let ph = 2.0 * std::f64::consts::PI * 5000.0 * i as f64 / fs;
            (a + 0.2 * ph.cos(), b + 0.2 * ph.sin())
        })
        .collect();
    let (i, q): (Vec<f32>, Vec<f32>) = v.iter().map(|&(a, b)| (a as f32, b as f32)).unzip();
    let mut o = Othr::iq(48000.0, Quality::Best);
    let (mut oi, mut oq) = (vec![0f32; n], vec![0f32; n]);
    o.process_iq(&i, &q, &mut oi, &mut oq);
    let lat = o.latency();
    assert_eq!(&oi[lat..], &i[..n - lat]);
    assert_eq!(&oq[lat..], &q[..n - lat]);
    assert_eq!(o.locks(), 0);
}

#[test]
fn audio_finds_a_radar_takes_it_out_and_lets_go() {
    let c = &cases()[0];
    let n = c.input.len();
    let mut rng = Rng(11);
    let vo = voice(&mut rng, n, 0.2, AUDIO);
    let mut o = Othr::audio(12000.0, Quality::Best);
    let mut y = vec![0f32; n];
    let mut locked_at = None;
    let mut released_at = None;
    for (k, (xi, yi)) in c.input.chunks(1024).zip(y.chunks_mut(1024)).enumerate() {
        o.process_audio(xi, yi);
        let t = (k + 1) as f64 * 1024.0 / AUDIO;
        if locked_at.is_none() && !o.radars().is_empty() {
            locked_at = Some(t);
            let r = o.radar(0).unwrap();
            assert!((r.rate_hz - 40.0).abs() < 0.05, "{r:?}");
        }
        if locked_at.is_some() && released_at.is_none() && o.radars().is_empty() {
            released_at = Some(t);
        }
    }
    // (the radar from 1 s; the reference's figures: about a second to lock, 4.5 s to let go after it stops at 6 s)
    let locked_at = locked_at.unwrap();
    assert!(locked_at > 1.0 && locked_at < 2.6, "{locked_at}");
    let released_at = released_at.unwrap();
    assert!(released_at > 6.0 && released_at < 11.5, "{released_at}");
    let y = aligned(&o, &y, 1);
    // Voice against what's left, from 3 s to 5.5 s: the radar was 15 dB over it (the README: +7.6 dB after, for a strong
    // 29B6 across the passband).
    let (a, b) = (3 * AUDIO as usize, (5.5 * AUDIO) as usize);
    let err: Vec<f32> = (a..b).map(|i| y[i] - vo[i] as f32).collect();
    let raw: Vec<f32> = (a..b).map(|i| c.input[i] - vo[i] as f32).collect();
    let v: Vec<f32> = (a..b).map(|i| vo[i] as f32).collect();
    let before = 10.0 * (power(&v) / power(&raw)).log10();
    let after = 10.0 * (power(&v) / power(&err)).log10();
    assert!(before < -10.0 && after > 6.0, "{before:.1} dB → {after:.1} dB");
    // Once let go, the input again, sample for sample.
    let tail = 11 * AUDIO as usize;
    assert_eq!(&y[tail..n - o.latency()], &c.input[tail..n - o.latency()]);
}

#[test]
fn iq_finds_two_radars_each_where_it_is() {
    let c = &cases()[2];
    let (out, _) = run(c);
    let fs = 48_000.0;
    let n = c.input.len() / 2;
    let mut rng = Rng(7);
    let noise = cnoise(&mut rng, n, 0.05);
    // What's left against the noise, 2 s to 3.5 s (both locked, before the retune): the radars were 15 dB over it.
    let o = Othr::iq(48000.0, Quality::Best);
    let lat = o.latency();
    let (a, b) = (2 * fs as usize, (3.5 * fs) as usize);
    let (mut err, mut raw, mut nz) = (0f64, 0f64, 0f64);
    for i in a..b {
        let (yi, yq) = (out[2 * (i + lat)] as f64, out[2 * (i + lat) + 1] as f64);
        let (ni, nq) = (noise[i].0 as f32 as f64, noise[i].1 as f32 as f64);
        err += (yi - ni).powi(2) + (yq - nq).powi(2);
        raw += (c.input[2 * i] as f64 - ni).powi(2) + (c.input[2 * i + 1] as f64 - nq).powi(2);
        nz += ni * ni + nq * nq;
    }
    let before = 10.0 * (nz / raw).log10();
    let after = 10.0 * (nz / err).log10();
    assert!(before < -10.0 && after > 5.0, "{before:.1} dB → {after:.1} dB");
    // Both radars, with their rates, places and widths.
    let mut o = Othr::iq(48000.0, Quality::Best);
    let k = (3.5 * fs) as usize;
    let (i, q): (Vec<f32>, Vec<f32>) = (0..k).map(|j| (c.input[2 * j], c.input[2 * j + 1])).unzip();
    let (mut oi, mut oq) = (vec![0f32; k], vec![0f32; k]);
    o.process_iq(&i, &q, &mut oi, &mut oq);
    let mut rs = o.radars();
    rs.sort_by(|a, b| a.centre_hz.total_cmp(&b.centre_hz));
    assert_eq!(rs.len(), 2, "{rs:?}");
    assert!((rs[0].rate_hz - 40.0).abs() < 0.01 && (rs[1].rate_hz - 50.0).abs() < 0.01, "{rs:?}");
    assert!((rs[0].centre_hz + 13_000.0).abs() < 500.0 && (rs[1].centre_hz - 10_500.0).abs() < 500.0, "{rs:?}");
    assert!((rs[0].width_hz - 12_000.0).abs() < 1000.0 && (rs[1].width_hz - 15_000.0).abs() < 1000.0, "{rs:?}");
}

/// The power of complex samples (a power of two of them) in each band of |frequency|, Hann-windowed.
fn band_powers(x: &[(f32, f32)], fs: f64, bands: &[(f64, f64)]) -> Vec<f64> {
    let len = x.len();
    let w = |k: usize| (0.5 - 0.5 * (2.0 * PI * k as f64 / len as f64).cos()) as f32;
    let (mut re, mut im): (Vec<f32>, Vec<f32>) = x.iter().enumerate().map(|(k, &(a, b))| (a * w(k), b * w(k))).unzip();
    math::Fft::new(len as i32).forward(&mut re, &mut im);
    bands
        .iter()
        .map(|&(lo, hi)| {
            (0..len)
                .filter(|&k| {
                    let hz = (if k < len / 2 { k as f64 } else { k as f64 - len as f64 } * fs / len as f64).abs();
                    hz >= lo && hz < hi
                })
                .map(|k| re[k] as f64 * re[k] as f64 + im[k] as f64 * im[k] as f64)
                .sum()
        })
        .collect()
}

#[test]
fn its_skirts_go_too_where_the_reference_left_them() {
    // A 40/s radar 12 kHz wide, 23 dB over the noise, whose sweep also reaches ±15 kHz 4 dB under it (a real one's
    // tails: on 40 m, lines a kilohertz and more past its 6 dB edges): what's left of it 8.5 to 12 kHz out, beyond
    // its region and the reference's 1.5 kHz margin, against what the reference leaves there. The radar's own band
    // as well taken out, and nothing added to the noise.
    let fs = 48_000.0;
    let n = 6 * fs as usize;
    let mut rng = Rng(11);
    let noise = cnoise(&mut rng, n, 0.05);
    let radar =
        sum(&radar(n, fs, 40.0, -6_000.0, 12_000.0, 0.3, 0, n), &radar(n, fs, 40.0, -15_000.0, 30_000.0, 0.02, 0, n));
    let input = sum(&radar, &noise);
    let (i, q): (Vec<f32>, Vec<f32>) = input.iter().map(|&(a, b)| (a as f32, b as f32)).unzip();
    // What's left, 2.5 s on (locked), in each band of frequency: the output less the noise, lined up; and the radar
    // itself there.
    let from = (2.5 * fs) as usize;
    let bands = [(0.0, 5_000.0), (8_500.0, 12_000.0), (0.0, 24_000.0)];
    let left = |mut o: Othr| {
        let (mut oi, mut oq) = (vec![0f32; n], vec![0f32; n]);
        o.process_iq(&i, &q, &mut oi, &mut oq);
        let lat = o.latency();
        let e = |k: usize| (oi[k + lat] - noise[k].0 as f32, oq[k + lat] - noise[k].1 as f32);
        band_powers(&(from..from + (1 << 16)).map(e).collect::<Vec<_>>(), fs, &bands)
    };
    let r = band_powers(
        &radar[from..from + (1 << 16)].iter().map(|&(a, b)| (a as f32, b as f32)).collect::<Vec<_>>(),
        fs,
        &bands,
    );
    let (rin, rout) = (r[0], r[1]);
    let [ref_in, ref_skirt, ref_all] = left(Othr::with(48000.0, true, 0.2, 1, 8, 2))[..] else { unreachable!() };
    let [in_, skirt, all] = left(Othr::iq(48000.0, Quality::Best))[..] else { unreachable!() };
    let db = |a: f64, b: f64| 10.0 * (a / b).log10();
    // the reference: the skirts there as they were; this: 10 dB and more taken out of them (11.5: from 4 dB under
    // the noise, about what a comb's estimate gets there)
    assert!(db(ref_skirt, rout).abs() < 1.5, "{:.1}", db(ref_skirt, rout));
    assert!(db(skirt, rout) < -10.0, "{:.1}", db(skirt, rout));
    // the radar's own band as the reference takes it, and in all no more left than it leaves
    assert!(db(in_, rin) < -25.0 && db(ref_in, rin) < -25.0, "{:.1} {:.1}", db(in_, rin), db(ref_in, rin));
    assert!(db(all, ref_all) < -3.0, "{:.1}", db(all, ref_all));
}

#[test]
fn a_narrow_repeating_signal_is_left_alone() {
    // A 40 Hz sweep only 3 kHz wide (a data mode's width, not a radar's) in 48 kHz IQ: no core for it.
    let fs = 48_000.0;
    let n = 5 * fs as usize;
    let mut rng = Rng(31);
    let v = sum(&radar(n, fs, 40.0, 2_000.0, 3_000.0, 0.3, 0, n), &cnoise(&mut rng, n, 0.05));
    let (i, q): (Vec<f32>, Vec<f32>) = v.iter().map(|&(a, b)| (a as f32, b as f32)).unzip();
    let mut o = Othr::iq(48000.0, Quality::Best);
    let (mut oi, mut oq) = (vec![0f32; n], vec![0f32; n]);
    o.process_iq(&i, &q, &mut oi, &mut oq);
    assert_eq!(o.locks(), 0);
    let lat = o.latency();
    assert_eq!(&oi[lat..], &i[..n - lat]);
}

#[test]
fn rates_it_cannot_run_at_pass_through() {
    for (iq, fs) in [(false, 48_000.0), (false, 6_000.0), (true, 768_000.0), (true, 4_000.0)] {
        let mut o = Othr::with(fs, iq, 0.2, 1, 8, 2);
        assert!(!o.supported() && o.latency() == 0);
        let x: Vec<f32> = (0..5000).map(|i| (i as f32 * 0.01).sin()).collect();
        let (mut a, mut b) = (vec![0f32; 5000], vec![0f32; 5000]);
        if iq {
            o.process_iq(&x, &x, &mut a, &mut b);
            assert_eq!(b, x);
        } else {
            o.process_audio(&x, &mut a);
        }
        assert_eq!(a, x);
    }
}

#[test]
fn fast_is_one_pass_and_half_the_delay() {
    let (b, f) = (Othr::iq(96000.0, Quality::Best), Othr::iq(96000.0, Quality::Fast));
    assert!(f.latency() < b.latency() * 6 / 10, "{} {}", f.latency(), b.latency());
    let (b, f) = (Othr::audio(12000.0, Quality::Best), Othr::audio(12000.0, Quality::Fast));
    assert_eq!((b.latency(), f.latency()), (6478, 3303));
    // (the README's 540 ms and 275 ms at 12 kHz; 614 ms for IQ)
    assert_eq!(Othr::iq(48000.0, Quality::Best).latency(), 29459);
}
