use super::rx::{Event, Polarity, Rx, RxSettings};
use super::*;

/// A small, seeded noise source (xorshift, Box–Muller).
struct Noise(u64);
impl Noise {
    fn u(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn g(&mut self) -> f64 {
        let (a, b) = (self.u().max(1e-300), self.u());
        (-2.0 * a.ln()).sqrt() * (2.0 * PI * b).cos()
    }
}

/// The whole waveform for `text` (pushed at once, then ended).
fn wave(s: Settings, mark: f64, rate: u32, text: &str) -> Vec<f32> {
    let mut tx = Tx::new(s, mark, rate);
    tx.push(text);
    tx.end();
    let mut out = vec![];
    let mut buf = vec![0f32; 1000];
    loop {
        let n = tx.fill(&mut buf);
        out.extend_from_slice(&buf[..n]);
        if n < buf.len() {
            return out;
        }
    }
}

/// The text a receiver prints for `x` (and whether it ended locked in reverse).
fn decode(rs: RxSettings, rate: u32, x: &[f32]) -> (String, bool) {
    let mut rx = Rx::new(rs, rate);
    let mut text = String::new();
    // (and half a second of silence after: a character is out once a spectrum has seen past it)
    let x: Vec<f32> = x.iter().copied().chain(std::iter::repeat_n(0.0, rate as usize / 2)).collect();
    for c in x.chunks(512) {
        rx.process(c);
        for e in rx.take_events() {
            if let Event::Char(ch, _) = e {
                text.push(ch);
            }
        }
    }
    (text, rx.reverse())
}

/// Characters of `want` not read right (an edit distance), as a share.
fn cer(want: &str, got: &str) -> f64 {
    let (a, b): (Vec<char>, Vec<char>) = (want.chars().collect(), got.chars().collect());
    let mut d: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut prev = d[0];
        d[0] = i;
        for j in 1..=b.len() {
            let t = d[j];
            d[j] = (d[j] + 1).min(d[j - 1] + 1).min(prev + (a[i - 1] != b[j - 1]) as usize);
            prev = t;
        }
    }
    d[b.len()] as f64 / a.len() as f64
}

/// (rx's SIGNAL_DB: noise alone must stay under it)
const SIGNAL_DB_TEST: f64 = -15.0;

const MSG: &str = "CQ CQ CQ DE K1ABC K1ABC K1ABC PSE K\nK1ABC DE W9XYZ UR 599 599 IN 12345 TU 73\n";

fn rx_settings(mark: f64) -> RxSettings {
    RxSettings { hi_hz: mark, ..Default::default() }
}

/// White noise for a signal-to-noise ratio (dB) in 3 kHz (the tone's power over the noise's in 3 kHz), at 12 kHz.
fn add_noise(x: &mut [f32], snr_db: f64, seed: u64) {
    let mut n = Noise(seed);
    // the tone: amplitude 1, power ½; the noise: σ² over 6 kHz, so (3/6) σ² in 3 kHz
    let sigma = (0.5 / 10f64.powf(snr_db / 10.0) * 2.0).sqrt();
    for v in x.iter_mut() {
        *v = (*v as f64 + sigma * n.g()) as f32;
    }
}

#[test]
fn baudot_tables_and_what_can_be_sent() {
    assert_eq!(sendable("cq de k1abc/p 599 #12\r\nok?"), "CQ DE K1ABC/P 599 #12\nOK?");
    assert_eq!(sendable("a+b=c @"), "ABC ");
    assert_eq!(lookup('E'), Some((1, Some(false))));
    assert_eq!(lookup('3'), Some((1, Some(true))));
    assert_eq!(lookup(' '), Some((SPACE, None)));
    // every sendable character reads back from its codes
    for c in "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-?:$!&#'().,;/\"".chars() {
        let (code, figs) = lookup(c).unwrap();
        let codes = [if figs == Some(true) { FIGS } else { LTRS }, code];
        assert_eq!(decode_codes(&codes), c.to_string());
    }
}

#[test]
fn settings_from_the_options() {
    assert_eq!(Settings::from_options([]).unwrap(), Settings::default());
    let s = Settings::from_options([("baud", "50"), ("shift", "850"), ("reverse", "1")]).unwrap();
    assert_eq!((s.baud, s.shift, s.reverse), (50.0, 850.0, true));
    assert_eq!(s.space_hz(1000.0), 1850.0);
    assert_eq!(Settings::default().space_hz(1585.0), 1415.0);
    assert!(Settings::from_options([("baud", "110")]).is_err());
    assert!(Settings::from_options([("shift", "300")]).is_err());
    assert!(Settings::from_options([("speed", "45")]).is_err());
}

#[test]
fn the_keying_is_timed_and_continuous() {
    let s = Settings::default();
    let rate = 48_000;
    let x = wave(s, 1585.0, rate, "RY");
    // lead, 3 LTRS, R and Y (letters: no shift), tail: 0.15 s + 5 × 7.5 bits + 0.1 s
    let want = (0.15 + 5.0 * 7.5 / 45.45 + 0.1) * rate as f64;
    assert!((x.len() as f64 - want).abs() < 3.0 * rate as f64 / 45.45 / 10.0, "{} vs {want}", x.len());
    // constant envelope and continuous phase: no sample-to-sample step bigger than the highest tone makes
    let max_step = 2.0 * PI * 1585.0 / rate as f64;
    for w in x.windows(2) {
        assert!(w[0].abs() <= 1.0 && (w[1] - w[0]).abs() as f64 <= max_step * 1.01);
    }
}

#[test]
fn the_spectrum_stays_within_its_channel() {
    // A long random text: the power more than 250 Hz from the tones' centre, against the total.
    let s = Settings::default();
    let rate = 12_000;
    let text: String = (0..300).map(|i| "THE QUICK BROWN FOX 0123456789 "[(i * 7) % 31..][..1].to_string()).collect();
    let x = wave(s, 1585.0, rate, &text);
    let n = 8192;
    let mut psd = vec![0f64; n / 2];
    let mut frames = 0;
    for c in x.chunks_exact(n) {
        let mut re: Vec<f64> = c
            .iter()
            .enumerate()
            .map(|(i, &v)| v as f64 * (0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos()))
            .collect();
        let mut im = vec![0f64; n];
        super::rx::fft(&mut re, &mut im);
        for b in 0..n / 2 {
            psd[b] += re[b] * re[b] + im[b] * im[b];
        }
        frames += 1;
    }
    assert!(frames > 3);
    let bin = rate as f64 / n as f64;
    let centre = 1585.0 - 85.0;
    let total: f64 = psd.iter().sum();
    let out: f64 =
        psd.iter().enumerate().filter(|(b, _)| ((*b as f64 * bin) - centre).abs() > 250.0).map(|(_, p)| p).sum();
    let db = 10.0 * (out / total).log10();
    assert!(db < -40.0, "{db:.1} dB outside ±250 Hz");
}

#[test]
fn the_echo_counts_what_has_gone_and_figures_are_shifted() {
    let s = Settings::default();
    let mut tx = Tx::new(s, 1585.0, 12_000);
    assert_eq!(tx.push("de 599\n"), "DE 599\n");
    tx.end();
    let mut buf = vec![0f32; 12_000];
    tx.fill(&mut buf[..1200]);
    assert_eq!((tx.accepted(), tx.sent()), (0, 0));
    let mut x = buf[..1200].to_vec();
    loop {
        let n = tx.fill(&mut buf);
        x.extend_from_slice(&buf[..n]);
        if n < buf.len() {
            break;
        }
    }
    assert_eq!((tx.accepted(), tx.sent()), (7, 7));
    let (got, _) = decode(rx_settings(1585.0), 12_000, &x);
    assert_eq!(got, "DE 599\n");
}

#[test]
fn it_idles_on_diddles_then_ends_itself() {
    let mut tx = Tx::new(Settings::default(), 1585.0, 1000);
    tx.push("HI");
    let mut buf = vec![0f32; 1000];
    let mut secs = 0;
    while tx.fill(&mut buf) == buf.len() {
        secs += 1;
        assert!(secs < 40);
    }
    assert!((IDLE_LIMIT_S as i32..IDLE_LIMIT_S as i32 + 3).contains(&secs), "{secs}");
    assert!(tx.is_finished());
    assert_eq!(tx.push("MORE"), "");
}

#[test]
fn a_space_in_figures_then_a_letter_or_figure_is_shifted_both_ways() {
    // Read with and without unshift-on-space, the same text either way.
    let x = wave(Settings::default(), 1585.0, 12_000, "599 599 TU 73 73\n");
    for usos in [true, false] {
        let (got, _) = decode(RxSettings { usos, ..rx_settings(1585.0) }, 12_000, &x);
        assert_eq!(got, "599 599 TU 73 73\n", "usos {usos}");
    }
}

#[test]
fn reads_clean_and_in_noise() {
    let x = wave(Settings::default(), 1585.0, 12_000, MSG);
    assert_eq!(decode(rx_settings(1585.0), 12_000, &x).0, MSG);
    for (snr, max) in [(10.0, 0.0), (0.0, 0.02), (-4.0, 0.08)] {
        let mut worst: f64 = 0.0;
        for seed in 1..=4 {
            let mut y = x.clone();
            add_noise(&mut y, snr, seed);
            let (got, _) = decode(rx_settings(1585.0), 12_000, &y);
            worst = worst.max(cer(MSG, &got));
        }
        assert!(worst <= max, "{snr} dB: {:.1} % of characters wrong", worst * 100.0);
    }
}

#[test]
fn follows_a_mistuned_station() {
    // Set 40 Hz off: the spectrum search, then the AFC, put it on the tones.
    let x = wave(Settings::default(), 1625.0, 12_000, &format!("{MSG}{MSG}"));
    // (and half a second after: a character is out once a spectrum has seen past it)
    let mut y: Vec<f32> = x.iter().copied().chain(std::iter::repeat_n(0.0, 6_000)).collect();
    add_noise(&mut y, 6.0, 9);
    let mut rx = Rx::new(rx_settings(1585.0), 12_000);
    let mut text = String::new();
    for c in y.chunks(512) {
        rx.process(c);
        for e in rx.take_events() {
            if let Event::Char(ch, _) = e {
                text.push(ch);
            }
        }
    }
    assert!((rx.hi_now() - 1625.0).abs() < 3.0, "tuned to {}", rx.hi_now());
    assert!(text.ends_with(MSG), "{text:?}");
}

#[test]
fn finds_the_tones_near_a_click() {
    let x = wave(Settings::default(), 1700.0, 12_000, MSG);
    let mut rx = Rx::new(RxSettings { afc: false, ..rx_settings(1500.0) }, 12_000);
    rx.process(&x[..24_000]);
    let f = rx.find(1650.0, 120.0).unwrap();
    // (within a couple of bins: the AFC finishes it)
    assert!((f - 1700.0).abs() < 6.0, "{f}");
    assert_eq!(rx.find(900.0, 100.0), None);
}

#[test]
fn reads_a_reversed_station_and_says_so() {
    let x = wave(Settings { reverse: true, ..Default::default() }, 1415.0, 12_000, MSG);
    // the higher tone is the space here: the receiver's higher tone 1585
    let (got, rev) = decode(rx_settings(1585.0), 12_000, &x);
    assert_eq!((got.as_str(), rev), (MSG, true));
    let (got, _) = decode(RxSettings { polarity: Polarity::Normal, ..rx_settings(1585.0) }, 12_000, &x);
    assert!(cer(MSG, &got) > 0.5, "read reversed as normal: {got:?}");
    let x = wave(Settings::default(), 1585.0, 12_000, MSG);
    assert_eq!(decode(rx_settings(1585.0), 12_000, &x), (MSG.to_string(), false));
}

#[test]
fn other_speeds_and_shifts() {
    for (baud, shift) in [(50.0, 170.0), (75.0, 170.0), (45.45, 850.0), (50.0, 450.0)] {
        let s = Settings { baud, shift, reverse: false };
        let x = wave(s, 2000.0, 12_000, MSG);
        let (got, _) = decode(RxSettings { hi_hz: 2000.0, shift, baud, ..Default::default() }, 12_000, &x);
        assert_eq!(got, MSG, "{baud} baud, {shift} Hz");
    }
}

/// A signal through an HF channel (Watterson): paths of (delay s, two-sided Doppler spread Hz), each a complex gain
/// with a Gaussian Doppler spectrum, mean power 1 between them.
fn watterson(x: &[f32], rate: f64, paths: &[(f64, f64)], seed: u64) -> Vec<f32> {
    let mut r = Noise(seed);
    let n = x.len();
    let nn = n.next_power_of_two();
    // the analytic signal (the inverse: conjugate, forward, conjugate)
    let (mut re, mut im) = (x.iter().map(|&v| v as f64).collect::<Vec<_>>(), vec![0f64; nn]);
    re.resize(nn, 0.0);
    crate::rx::fft(&mut re, &mut im);
    for k in 1..nn / 2 {
        re[k] *= 2.0;
        im[k] *= 2.0;
    }
    for k in nn / 2 + 1..nn {
        re[k] = 0.0;
        im[k] = 0.0;
    }
    for v in im.iter_mut() {
        *v = -*v;
    }
    crate::rx::fft(&mut re, &mut im);
    let z: Vec<(f64, f64)> = (0..n).map(|i| (re[i] / nn as f64, -im[i] / nn as f64)).collect();
    let mut y = vec![0f64; n];
    let k = 1.0 / (paths.len() as f64).sqrt();
    for &(delay, spread) in paths {
        // the path's gain at 200 Hz: white noise through a Gaussian (σ = spread/2), unit power, then interpolated
        let lr = 200.0;
        let m = (n as f64 / rate * lr) as usize + 8;
        let st = 1.0 / (2.0 * PI * spread / 2.0);
        let half = (4.0 * st * lr).ceil() as i64;
        let h: Vec<f64> = (-half..=half).map(|j| (-(j as f64 / lr).powi(2) / (2.0 * st * st)).exp()).collect();
        let hn = h.iter().map(|v| v * v).sum::<f64>().sqrt();
        let w: Vec<(f64, f64)> = (0..m + h.len()).map(|_| (r.g() / 2f64.sqrt(), r.g() / 2f64.sqrt())).collect();
        let g: Vec<(f64, f64)> = (0..m)
            .map(|i| {
                h.iter().enumerate().fold((0.0, 0.0), |(a, b), (j, hj)| (a + hj * w[i + j].0, b + hj * w[i + j].1))
            })
            .map(|(a, b)| (a / hn, b / hn))
            .collect();
        let ds = (delay * rate).round() as usize;
        for i in ds..n {
            let t = i as f64 / rate * lr;
            let (j, f) = (t as usize, t.fract());
            let (gr, gi) = (g[j].0 * (1.0 - f) + g[j + 1].0 * f, g[j].1 * (1.0 - f) + g[j + 1].1 * f);
            let (zr, zi) = z[i - ds];
            y[i] += k * (zr * gr - zi * gi);
        }
    }
    y.into_iter().map(|v| v as f32).collect()
}

#[test]
fn reads_through_hf_channels() {
    // The CCIR channels (Watterson): moderate (two paths 1 ms apart, 0.5 Hz spread) and poor (2 ms, 1 Hz) at 6 dB,
    // flutter (10 Hz) at 10 dB; the mean of four of each, each about half a minute.
    let text = MSG.repeat(4);
    let mut x = vec![0f32; 6_000];
    x.extend(wave(Settings::default(), 1585.0, 12_000, &text));
    for (name, paths, snr, bar) in [
        ("moderate", &[(0.0, 0.5), (0.001, 0.5)], 6.0, 0.04),
        ("poor", &[(0.0, 1.0), (0.002, 1.0)], 6.0, 0.05),
        ("flutter", &[(0.0, 10.0), (0.0005, 10.0)], 10.0, 0.06),
    ] {
        let mut sum = 0.0;
        for seed in 0..4u64 {
            let mut y = watterson(&x, 12_000.0, paths, 1000 + seed);
            add_noise(&mut y, snr, 2000 + seed);
            let (got, _) = decode(rx_settings(1585.0), 12_000, &y);
            sum += cer(&text, &got);
        }
        let mean = sum / 4.0;
        println!("{name} {snr} dB: {:.1} %", mean * 100.0);
        assert!(mean < bar, "{name} at {snr} dB: {:.1} % of characters wrong", mean * 100.0);
    }
}

#[test]
fn prints_nothing_from_noise_or_a_carrier() {
    // Accuracy first: two minutes of noise, then noise with a steady tone at the mark, print nothing.
    for (seed, carrier) in [(3u64, false), (4, false), (5, true)] {
        let mut y = vec![0f32; 12_000 * 120];
        if carrier {
            for (i, v) in y.iter_mut().enumerate() {
                *v = 0.3 * (2.0 * PI * 1585.0 * i as f64 / 12_000.0).sin() as f32;
            }
        }
        add_noise(&mut y, 0.0, seed);
        let (got, _) = decode(rx_settings(1585.0), 12_000, &y);
        assert!(got.is_empty(), "seed {seed}: {got:?}");
    }
}

#[test]
fn prints_nothing_after_the_carrier_drops() {
    // An over, then silence (noise only): what's printed ends with the over's last character, at any level.
    let text = "CQ CQ DE K1ABC K1ABC PSE K";
    let mut junk = vec![];
    for snr in [20.0, 6.0, 0.0, -6.0] {
        for seed in 0..12u64 {
            let mut x = vec![0f32; 6_000];
            x.extend(wave(Settings::default(), 1585.0, 12_000, text));
            x.extend(vec![0f32; 12_000 * 4]);
            add_noise(&mut x, snr, 100 + seed);
            let (got, _) = decode(rx_settings(1585.0), 12_000, &x);
            // (after the last word: nothing but the K, if that was read)
            let t = got.trim_end();
            let tail = t.rfind("PSE").map(|i| &t[i + 3..]);
            if tail.is_some_and(|x| !matches!(x.trim(), "" | "K")) || (tail.is_none() && t.len() > text.len()) {
                junk.push(format!("{snr} dB seed {seed}: {got:?}"));
            }
        }
    }
    assert!(junk.is_empty(), "printed after the end:\n{}", junk.join("\n"));
}

#[test]
fn an_over_cut_short_prints_no_broken_last_character() {
    // Halted mid-character (the carrier gone part way through a frame), at every point in a character: what's
    // printed is the text up to the cut, the character cut short not printed as another.
    let text = "THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG 0123456789";
    let full = wave(Settings::default(), 1585.0, 12_000, text);
    let mut bad = vec![];
    for snr in [20.0, 6.0] {
        for k in 0..44 {
            let cut = 24_000 + k * 276; // (2 s on, then 23 ms steps: past a character's 165 ms, several times)
            let mut x = vec![0f32; 6_000];
            x.extend_from_slice(&full[..cut]);
            x.extend(vec![0f32; 12_000 * 3]);
            add_noise(&mut x, snr, 500 + k as u64);
            let (got, _) = decode(rx_settings(1585.0), 12_000, &x);
            let g = got.trim();
            if !text.starts_with(g) || g.len() < 5 {
                bad.push(format!("{snr} dB, cut at {:.3} s: {got:?}", cut as f64 / 12_000.0));
            }
        }
    }
    assert!(bad.is_empty(), "{} of 88 wrong:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn locks_the_right_way_round_on_the_lead_in() {
    // Auto: an over starting with its LTRS lead-in, weak, after silence: read the right way round from the start
    // (reversed, the diddles look like BLANK characters, which must not make a lock).
    let text = "\nK1ABC DE M9PSY TNX FER RPT UR 579 579 BK";
    for seed in 0..8u64 {
        let mut x = vec![0f32; 12_000 * 2];
        x.extend(wave(Settings::default(), 1585.0, 12_000, text));
        add_noise(&mut x, -6.0, 300 + seed);
        let (got, rev) = decode(rx_settings(1585.0), 12_000, &x);
        assert!(!rev, "seed {seed}: reversed");
        assert!(cer(text.trim(), got.trim()) < 0.15, "seed {seed}: {got:?}");
        // (from the first call on: one character of it may be wrong, not the whole of it)
        let first: String = got.trim_start().chars().take(5).collect();
        assert!(cer("K1ABC", &first) <= 0.2, "seed {seed}: {got:?}");
    }
}

#[test]
fn measures_signal_to_noise_and_hears_nothing_in_noise() {
    // The SNR shown (in 3 kHz) follows the true one; noise alone reads as nothing heard.
    let x = wave(Settings::default(), 1585.0, 12_000, &MSG.repeat(2));
    for snr in [10.0, 0.0, -6.0, -10.0] {
        let mut y = x.clone();
        add_noise(&mut y, snr, 7);
        let mut rx = Rx::new(rx_settings(1585.0), 12_000);
        let mut got = vec![];
        for (i, c) in y.chunks(1200).enumerate() {
            rx.process(c);
            if i > 30 {
                got.push(rx.snr_db());
            }
        }
        let mean = got.iter().sum::<f64>() / got.len() as f64;
        assert!((mean - snr).abs() < 1.5, "{snr} dB read as {mean:.1}");
        assert!(rx.state() >= 1, "{snr} dB: nothing heard");
    }
    for seed in [11u64, 12, 13] {
        let mut y = vec![0f32; 12_000 * 30];
        add_noise(&mut y, 0.0, seed);
        let mut rx = Rx::new(rx_settings(1585.0), 12_000);
        let mut worst = -99f64;
        for (i, c) in y.chunks(1200).enumerate() {
            rx.process(c);
            if i > 10 {
                worst = worst.max(rx.snr_db());
                assert_eq!(rx.state(), 0, "seed {seed}: a signal in noise ({:.1} dB)", rx.snr_db());
            }
        }
        assert!(worst < SIGNAL_DB_TEST, "seed {seed}: noise read as {worst:.1} dB");
    }
}
