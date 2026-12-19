//! What the port must do, whatever the original did: every mode's picture back from its own signal, the timings the
//! modes are known by, the FSK ID read back, the live receiver keeping a picture and its sender's callsign.

use sstv::image::Image;
use sstv::live::{Event, Live, State};
use sstv::modes::{self, MODES, Mode};
use sstv::rx::{self, Found};
use sstv::tx::{self, TxOpts};

fn picture(w: usize, h: usize) -> Image {
    let mut im = Image::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 3;
            // (smooth: colour bars blurred by the decoder's filters would read as errors at sharp edges)
            im.px[i] = (128.0 + 100.0 * (x as f64 / w as f64 * 6.0).sin()) as u8;
            im.px[i + 1] = (128.0 + 100.0 * (y as f64 / h as f64 * 5.0).cos()) as u8;
            im.px[i + 2] = ((x + y) * 255 / (w + h)) as u8;
        }
    }
    im
}

/// The mean absolute difference per channel over the middle of the picture (its edges blur).
fn mean_err(a: &Image, b: &Image) -> f64 {
    assert_eq!((a.w, a.h), (b.w, b.h));
    let (mut s, mut n) = (0.0, 0usize);
    for y in a.h / 10..a.h - a.h / 10 {
        for x in a.w / 10..a.w - a.w / 10 {
            for c in 0..3 {
                let i = (y * a.w + x) * 3 + c;
                s += (a.px[i] as f64 - b.px[i] as f64).abs();
                n += 1;
            }
        }
    }
    s / n as f64
}

/// Luminance only, for the black-and-white modes.
fn grey(im: &Image) -> Image {
    let mut g = im.clone();
    for p in g.px.chunks_mut(3) {
        let y = (0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64 + 0.5) as u8;
        p.copy_from_slice(&[y, y, y]);
    }
    g
}

fn parallel<T: Send, R: Send>(items: Vec<T>, f: impl Fn(T) -> R + Sync) -> Vec<R> {
    let n = items.len();
    let queue = std::sync::Mutex::new(items.into_iter().enumerate().collect::<Vec<_>>());
    let out = std::sync::Mutex::new(Vec::with_capacity(n));
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |p| p.get()) {
            s.spawn(|| {
                while let Some((i, t)) = {
                    let next = queue.lock().unwrap().pop();
                    next
                } {
                    let r = f(t);
                    out.lock().unwrap().push((i, r));
                }
            });
        }
    });
    let mut out = out.into_inner().unwrap();
    out.sort_by_key(|o| o.0);
    out.into_iter().map(|o| o.1).collect()
}

#[test]
fn every_mode_decodes_its_own_picture() {
    let errs = parallel(MODES.iter().collect(), |m: &'static Mode| {
        let src = picture(m.width, m.height);
        let x = tx::encode(
            m,
            &src,
            &TxOpts { fs: 11025.0, snr_db: 30.0, clock_ppm: 50.0, freq_offset: 20.0, ..TxOpts::default() },
        );
        let r = rx::decode_recording(&x, 11025.0, None, rx::NR);
        assert_eq!(r.len(), 1, "{}: {} pictures", m.name, r.len());
        let d = &r[0];
        assert!(std::ptr::eq(d.mode, m), "{} read as {}", m.name, d.mode.name);
        assert_eq!(d.how, Found::Vis, "{}", m.name);
        assert!((d.info.clock_ppm - 50.0).abs() < 25.0, "{}: clock {} ppm", m.name, d.info.clock_ppm);
        assert!((d.info.offset - 20.0).abs() < 8.0, "{}: offset {} Hz", m.name, d.info.offset);
        assert!(d.info.snr > 20.0, "{}: S/N {} dB", m.name, d.info.snr);
        let want = if m.is_bw() { grey(&src) } else { src };
        let e = mean_err(&want, &d.image);
        (m.name, e)
    });
    for (name, e) in &errs {
        assert!(*e < 9.0, "{name}: the picture back {e:.1} levels from what was sent");
    }
}

#[test]
fn the_modes_take_as_long_as_theyre_known_to() {
    // (the picture's own time, no header: seconds)
    for (id, s) in [
        ("r36", 36.0),
        ("r72", 72.0),
        ("m1", 114.3),
        ("m2", 58.1),
        ("s1", 109.6),
        ("s2", 71.1),
        ("sdx", 268.9),
        ("pd50", 49.7),
        ("pd90", 90.0),
        ("pd120", 126.1),
        ("pd290", 288.7),
        ("sc180", 182.0),
        ("bw8", 8.0),
        ("bw12", 12.0),
    ] {
        let m = modes::by_id(id).unwrap();
        assert!((m.duration_s() - s).abs() < 0.1, "{}: {:.2} s", m.name, m.duration_s());
    }
}

#[test]
fn every_mode_has_its_own_id_and_header() {
    for (i, m) in MODES.iter().enumerate() {
        assert!(std::ptr::eq(modes::by_id(m.id).unwrap(), m));
        assert!(std::ptr::eq(modes::by_vis(m.vis).unwrap(), m), "{}", m.name);
        assert_eq!(modes::index(m), i);
        assert_eq!(m.height % m.rows, 0);
        assert!(m.seg.iter().any(|s| s.kind == modes::SegType::Sync));
    }
}

#[test]
fn a_picture_fits_a_mode_whatever_its_shape() {
    for (w, h) in [(1000, 700), (300, 200), (4000, 3000), (640, 496), (97, 1201)] {
        let f = picture(w, h).fit(320, 256);
        assert_eq!((f.w, f.h), (320, 256));
    }
    let p = picture(320, 256);
    assert_eq!(p.fit(320, 256), p);
    assert_eq!(p.resize(320, 256), p);
    // (a centred crop: a picture twice as wide keeps its middle)
    let mut wide = Image::new(640, 256);
    for y in 0..256 {
        for x in 0..640 {
            let v = if (160..480).contains(&x) { 200 } else { 10 };
            wide.px[(y * 640 + x) * 3..(y * 640 + x) * 3 + 3].copy_from_slice(&[v, v, v]);
        }
    }
    let f = wide.fit(320, 256);
    assert!(f.px.iter().all(|&v| v == 200));
}

#[test]
fn the_encoders_length_is_the_header_and_the_picture() {
    for id in ["m1", "s1", "pd120", "r36", "mp73n"] {
        let m = modes::by_id(id).unwrap();
        let o = TxOpts { fs: 48000.0, lead_ms: 0.0, tail_ms: 0.0, ..TxOpts::default() };
        let x = tx::encode(m, &picture(m.width, m.height), &o);
        let header = if m.is_narrow() { 0.300 + 0.100 + 0.022 + 24.0 * 0.022 } else { 0.910 };
        let want = ((header + m.duration_s()) * 48000.0).round() as usize;
        assert!(x.len().abs_diff(want) <= 1, "{}: {} samples, {} wanted", m.name, x.len(), want);
        assert!(x.iter().all(|v| v.abs() <= 0.5 + 1e-6));
    }
}

#[test]
fn the_fsk_id_reads_back() {
    for (call, fs, lead) in [("G4ABC", 11025.0, 1500.0), ("vk2xyz/p", 48000.0, 1900.0), ("JA1ABC-9", 12000.0, 1500.0)] {
        let mut x = vec![0f32; (fs * 0.3) as usize];
        x.extend(sstv::fskid::tx(call, fs, lead));
        x.extend(vec![0f32; (fs * 0.3) as usize]);
        tx::add_noise(&mut x, 0.5, 15.0, fs, 1);
        let mut d = sstv::demod::FmDemod::new(fs);
        let mut r = sstv::fskid::Rx::new(fs);
        let heard: Vec<String> = x.iter().filter_map(|&s| r.process(d.process(s))).collect();
        assert_eq!(heard, vec![call.to_uppercase()], "{call} at {fs}");
    }
    assert!(sstv::fskid::valid_call("G4ABC"));
    assert!(sstv::fskid::valid_call("VK2XYZ/P"));
    assert!(!sstv::fskid::valid_call("HELLO"));
    assert!(!sstv::fskid::valid_call("12345"));
    assert!(!sstv::fskid::valid_call("G4"));
    assert!(!sstv::fskid::valid_call("G4ABCDEFGHIJ"));
    assert!(!sstv::fskid::valid_call("g4abc"));
}

#[test]
fn the_live_receiver_keeps_a_picture_and_its_callsign() {
    let fs = 12000.0;
    let m = modes::by_id("m4").unwrap();
    let src = picture(m.width, m.height);
    let mut x = vec![0f32; (fs * 1.0) as usize];
    x.extend(tx::encode(m, &src, &TxOpts { fs, ..TxOpts::default() }));
    x.extend(sstv::fskid::tx("G4ABC", fs, 1500.0));
    x.extend(vec![0f32; (fs * 2.0) as usize]);
    tx::add_noise(&mut x, 0.5, 25.0, fs, 4);
    let mut l = Live::new(fs);
    let mut events = Vec::new();
    let mut saw_rx = false;
    for c in x.chunks(960) {
        l.push(c);
        saw_rx |= l.status().state == State::Rx;
        events.extend(l.take_events());
    }
    assert!(saw_rx);
    assert_eq!(l.status().state, State::Idle);
    let pics: Vec<_> = events.iter().filter_map(|e| if let Event::Picture(p) = e { Some(p) } else { None }).collect();
    assert_eq!(pics.len(), 1);
    let p = pics[0];
    assert!(std::ptr::eq(p.mode, m) && !p.partial && p.status.vis == 32);
    assert!(mean_err(&src, &p.image) < 9.0);
    assert!(p.meta.starts_with("mode=m4;vis=32;lines=128/128;"), "{}", p.meta);
    let calls: Vec<_> = events
        .iter()
        .filter_map(|e| if let Event::Call { call, picture } = e { Some((call.as_str(), *picture)) } else { None })
        .collect();
    assert_eq!(calls, vec![("G4ABC", Some(p.seq))]);
    assert!(events.iter().any(|e| matches!(e, Event::Message(m) if m.starts_with("VIS 32: Martin M4"))));
}

#[test]
fn the_live_receiver_takes_a_picture_off_when_transmitting() {
    let fs = 12000.0;
    let m = modes::by_id("r36").unwrap();
    let x = tx::encode(m, &picture(m.width, m.height), &TxOpts { fs, ..TxOpts::default() });
    let mut l = Live::new(fs);
    let mut events = Vec::new();
    for (i, c) in x.chunks(1200).enumerate() {
        if i == 200 {
            l.mute(true); // (20 s in: transmitting)
        }
        l.push(c);
        events.extend(l.take_events());
    }
    assert_eq!(l.status().state, State::Idle);
    let p: Vec<_> = events.iter().filter_map(|e| if let Event::Picture(p) = e { Some(p) } else { None }).collect();
    assert_eq!(p.len(), 1);
    assert!(p[0].partial && p[0].status.lines > 30 && p[0].status.lines < 120, "{} lines", p[0].status.lines);
}

#[test]
fn line_quality_is_two_db_a_character() {
    assert_eq!(sstv::live::q_encode(&[0, 1, 2, 3, 20, 40, 80, 255]), "0112AKez");
}

/// The frequency of a stretch of a waveform, Hz (from its rising zero crossings).
fn freq_of(x: &[f32], fs: f64) -> f64 {
    let ups: Vec<usize> = (1..x.len()).filter(|&i| x[i - 1] < 0.0 && x[i] >= 0.0).collect();
    (ups.len() - 1) as f64 * fs / (ups[ups.len() - 1] - ups[0]) as f64
}

#[test]
fn a_mirrored_transmission_has_its_tones_turned_over() {
    let fs = 48_000.0;
    let m = modes::by_id("m1").unwrap();
    let img = Image::new(m.width, m.height);
    let o = TxOpts { fs, lead_ms: 0.0, tail_ms: 0.0, ..TxOpts::default() };
    let (x, _) = sstv::tx::encode_with_phase(m, &img, &o);
    let (y, ph) = sstv::tx::encode_with_phase(m, &img, &TxOpts { mirror_hz: 3400.0, ..o });
    assert_eq!(x.len(), y.len());
    // (the leader, 1900 Hz, as 1500; the first sync, 1200 Hz, as 2200; black, 1500, as 1900)
    let at = |ms: f64| (ms * fs / 1000.0) as usize;
    assert!((freq_of(&x[at(20.0)..at(280.0)], fs) - 1900.0).abs() < 2.0);
    assert!((freq_of(&y[at(20.0)..at(280.0)], fs) - 1500.0).abs() < 2.0);
    let sync = at(910.0 + 0.5);
    assert!((freq_of(&y[sync..sync + at(4.0)], fs) - 2200.0).abs() < 30.0);
    assert!((freq_of(&y[sync + at(5.5)..sync + at(70.0)], fs) - 1900.0).abs() < 5.0);
    // (the ID too: its lead tone 1500 as 1900, its marks 2100 as 1300)
    let id = sstv::fskid::tx_from("G4ABC", fs, 1500.0, ph, 3400.0);
    assert!((freq_of(&id[at(20.0)..at(280.0)], fs) - 1900.0).abs() < 2.0);
    assert!((freq_of(&id[at(310.0)..at(390.0)], fs) - 1300.0).abs() < 2.0);
    assert_eq!(id.len(), sstv::fskid::tx("G4ABC", fs, 1500.0).len());
}
