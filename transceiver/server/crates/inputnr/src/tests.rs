use super::*;

/// The test input, as tools/reference.c makes it (integer arithmetic only, so the same here to the bit): a pulse
/// train whose period glides, through a two-pole resonator, plus noise at a level that steps; 0.5 s of digital
/// silence at 2 s.
fn make_input(n: usize) -> Vec<f32> {
    let mut seed = 12345u32;
    let mut lcg = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 16) as i32 - 32768
    };
    let (mut y1, mut y2, mut phase) = (0i32, 0i32, 0i32);
    (0..n)
        .map(|i| {
            let t = (i / 4800) as i32;
            let period = 160 + (t * 37) % 200;
            let pulse = if phase == 0 { 12000 } else { 0 };
            phase += 1;
            if phase >= period {
                phase = 0;
            }
            let on = (t / 5) % 3 != 2;
            let e = if on { pulse } else { 0 };
            let y = e + (y1 * 3 / 2) - (y2 * 3 / 4);
            y2 = y1;
            y1 = y;
            let noise = lcg() >> (1 + (t / 7) % 4);
            let mut v = y / 2 + noise;
            if (96_000..120_000).contains(&i) {
                v = 0;
            }
            v.clamp(-32768, 32767) as f32
        })
        .collect()
}

struct Ref {
    silent: bool,
    vad: f32,
    features: Vec<f32>,
    g: Vec<f32>,
    out: Vec<f32>,
}

/// The original's outputs for every tenth frame (9, 19, … 299) of 300.
fn reference() -> Vec<Ref> {
    let d = include_bytes!("../tests/data/ref.bin");
    let rec = 4 * (2 + 65 + 32 + 480);
    d.chunks_exact(rec)
        .map(|r| {
            let f = |o: usize, n: usize| -> Vec<f32> {
                r[o..o + 4 * n]
                    .chunks_exact(4)
                    .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
                    .collect()
            };
            Ref {
                silent: i32::from_le_bytes(r[..4].try_into().unwrap()) != 0,
                vad: f(4, 1)[0],
                features: f(8, 65),
                g: f(8 + 260, 32),
                out: f(8 + 388, 480),
            }
        })
        .collect()
}

fn worst(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
}

/// Against the original C (no SIMD, multiply-adds unfused): the features, the network's gains and voice
/// probability, and the audio, frame by frame through 3 s (voiced, unvoiced, digital silence and back).
#[test]
fn matches_the_original() {
    let x = make_input(300 * FRAME);
    let want = reference();
    let mut d = Denoise::new();
    let mut out = [0.0f32; FRAME];
    let (mut wf, mut wg, mut wv, mut wo, mut peak) = (0f32, 0f32, 0f32, 0f32, 0f32);
    for k in 0..300 {
        let input: &[f32; FRAME] = x[k * FRAME..(k + 1) * FRAME].try_into().unwrap();
        d.dbg = ([0.0; FEATURES], [0.0; BANDS]);
        let info = d.process(&mut out, input, 1.0);
        if k % 10 != 9 {
            continue;
        }
        let r = &want[k / 10];
        assert_eq!(info.silent, r.silent, "frame {k}");
        wf = wf.max(worst(&d.dbg.0, &r.features));
        wg = wg.max(worst(&d.dbg.1, &r.g));
        wv = wv.max((info.vad - r.vad).abs());
        wo = wo.max(worst(&out, &r.out));
        peak = peak.max(r.out.iter().fold(0.0f32, |m, v| m.max(v.abs())));
    }
    eprintln!(
        "worst: features {wf:.2e}, gains {wg:.2e}, vad {wv:.2e}, audio {wo:.2e} (of {peak:.1} peak, 16-bit scale)"
    );
    assert!(
        wf < 1e-3 && wg < 1e-3 && wv < 1e-3,
        "features {wf}, gains {wg}, vad {wv}"
    );
    assert!(wo < 0.05, "audio {wo} (16-bit scale)");
}

/// With strength 0 the output is the input, delayed by `LATENCY` and through the original's 15 Hz high-pass (the
/// window's halves power-complementary: rebuilt exactly).
#[test]
fn strength_zero_passes_the_input_delayed() {
    let n = 100 * FRAME;
    let x: Vec<f32> = (0..n)
        .map(|i| 8000.0 * (i as f32 * 2.0 * std::f32::consts::PI * 440.0 / 48_000.0).sin())
        .collect();
    let mut d = Denoise::new();
    let mut y = vec![0.0f32; n];
    for k in 0..100 {
        let (i, o) = (k * FRAME, (k + 1) * FRAME);
        let mut out = [0.0f32; FRAME];
        d.process(&mut out, x[i..o].try_into().unwrap(), 0.0);
        y[i..o].copy_from_slice(&out);
    }
    // (the expected: the input through the same high-pass)
    let mut mem = [0.0f64; 2];
    let hp: Vec<f32> = x
        .iter()
        .map(|&xi| {
            let yi = xi as f64 + mem[0];
            mem[0] = mem[1] + (-2.0 * xi as f64 - (-1.99599f32) as f64 * yi);
            mem[1] = xi as f64 - 0.99600f32 as f64 * yi;
            yi as f32
        })
        .collect();
    let w = worst(&y[50 * FRAME..], &hp[50 * FRAME - LATENCY..n - LATENCY]);
    assert!(w < 8000.0 * 2e-3, "{w}");
}

/// Room noise under speech-like audio comes down: white noise alone loses most of its energy.
#[test]
fn noise_alone_comes_down() {
    let mut seed = 7u32;
    let mut d = Denoise::new();
    let (mut ein, mut eout) = (0f64, 0f64);
    // (the meter's least reduction over the noise)
    let mut red = -100f32;
    for k in 0..300 {
        let mut input = [0.0f32; FRAME];
        for v in input.iter_mut() {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *v = ((seed >> 16) as f32 - 32768.0) * 0.05;
        }
        let mut out = [0.0f32; FRAME];
        let info = d.process(&mut out, &input, 1.0);
        if k >= 100 {
            red = red.max(info.reduction_db);
            ein += input.iter().map(|v| (*v as f64).powi(2)).sum::<f64>();
            eout += out.iter().map(|v| (*v as f64).powi(2)).sum::<f64>();
        }
    }
    let db = 10.0 * (ein / eout.max(1e-9)).log10();
    assert!(db > 20.0, "only {db:.1} dB down");
    assert!(red < -20.0, "the meter said {red:.1} dB");
}
