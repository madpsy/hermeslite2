use super::*;
use crate::receivers::{AudioFrame, ReceiverSpec};
use dsp::demod::{AgcSpeed, Mode};
use kiwioffload::BoardKind;
use std::cell::RefCell;
use std::f64::consts::TAU;

const ADC: f64 = 66_666_368.2;
const NOMINAL: f64 = 66_666_666.0;

pub(crate) fn spec(freq_hz: f64, mode: Mode, rate: u32) -> ReceiverSpec {
    let (low_hz, high_hz) = mode.default_passband();
    ReceiverSpec {
        freq_hz,
        mode,
        low_hz,
        high_hz,
        cw_pitch_hz: 600.0,
        agc: AgcSpeed::Off,
        agc_tuning: Default::default(),
        eq_on: false,
        eq_graphic: false,
        eq: vec![],
        gain_db: 0.0,
        rate,
        nr: None,
        raw: false,
        squelch: None,
        squelch_hang_s: 0.5,
        nb: None,
        notches: vec![],
        anf: false,
        apf: None,
        sam_sideband: 0,
        binaural: false,
        ctcss_hz: 0.0,
        cw_decode: false,
        adaptive: None,
        diversity: None,
        othr: None,
    }
}

fn target() -> BoxTarget {
    BoxTarget { box_id: 1, label: "Test box".into(), host: "192.0.2.9".into(), port: 9073, web_port: 8073, cal_db: 0.0 }
}

/// What the box was asked, in order.
#[derive(Default)]
struct Mock {
    log: RefCell<Vec<String>>,
    next: RefCell<u32>,
}

impl Kbridge for Mock {
    fn set_slice(&self, slice: u32, s: &SliceSpec) -> Result<(), kiwioffload::Error> {
        self.log.borrow_mut().push(format!("set {slice} {:.0} {:.0} {}", s.center_hz, s.width_hz, s.bits));
        Ok(())
    }
    fn retune(&self, slice: u32, center_hz: f64) -> Result<(), kiwioffload::Error> {
        self.log.borrow_mut().push(format!("retune {slice} {center_hz:.0}"));
        Ok(())
    }
    fn delete_slice(&self, slice: u32) -> Result<(), kiwioffload::Error> {
        self.log.borrow_mut().push(format!("delete {slice}"));
        Ok(())
    }
    fn free_slice(&self) -> Option<u32> {
        let mut n = self.next.borrow_mut();
        *n += 1;
        Some(4 + *n)
    }
}

fn time_map(src: TimeSource) -> TimeMap {
    TimeMap {
        src,
        map_ticks: 1_000_000_000,
        map_utc: 1_797_710_131.25,
        adc_hz: ADC,
        age_s: 0.1,
        t_off_c0: 37.0,
        t_off_c1: 1.5,
        seq: 1,
    }
}

fn active(slice: u32, rel: u32, r: u32, freq_hz: f64) -> Event {
    Event::Slice(SliceMsg {
        slice,
        ddc: Some(2),
        rel,
        status: SliceStatus::Active,
        r,
        gain: 4,
        lanes: false,
        bits: 12,
        freq_hz,
        fs: NOMINAL / (2.0 * r as f64),
        msg: "created".into(),
    })
}

/// A box's thread with one receiver on it (id 1), its slice made at `center`: the thread, the sink, the mock.
fn one(s: ReceiverSpec) -> (BoxThread, Arc<AudioSink>, Mock, Arc<Mutex<KiwiStatus>>) {
    let mut b = BoxThread::new(target(), Arc::default());
    let sink = AudioSink::new(Arc::new(tokio::sync::Notify::new()));
    let status = Arc::new(Mutex::new(KiwiStatus::default()));
    let rx = BoxRx::new(s, sink.clone(), status.clone(), Arc::default());
    b.command(Cmd::Add { id: 1, rx: Box::new(rx) }, None);
    let m = Mock::default();
    b.slices(&m);
    (b, sink, m, status)
}

/// `secs` of a carrier of complex amplitude `amp` at `hz` (absolute) on a slice at `center`, R `r`, in blocks the
/// size kbridge sends (15 groups of 21 samples at 12 bits, roughly): the frames that came.
#[allow(clippy::too_many_arguments)]
fn feed_tone(
    b: &mut BoxThread,
    sink: &AudioSink,
    slice: u32,
    r: u32,
    center: f64,
    hz: f64,
    amp: f64,
    secs: f64,
    from: u64,
) -> Vec<AudioFrame> {
    let fs = ADC / (2.0 * r as f64);
    let total = (secs * fs) as u64;
    let mut k = from;
    let mut frames = Vec::new();
    while k < from + total {
        let n = 315.min(from + total - k);
        let iq: Vec<Complex32> = (k..k + n)
            .map(|i| Complex32::from_polar(amp as f32, (TAU * ((hz - center) * i as f64 / fs).fract()) as f32))
            .collect();
        b.event(
            Event::Iq(IqBlock {
                ddc: 2,
                slice: Some(slice),
                epoch: 1,
                r,
                rtick: 5_000_000,
                bits: 12,
                gain: 4,
                index: k,
                iq,
            }),
            None,
        );
        k += n;
        frames.extend(sink.frames.lock().drain(..));
    }
    frames
}

#[test]
fn a_receiver_wants_a_slice_round_it() {
    let board = Board::of(BoardKind::KiwiSdr);
    let usb = spec(7_074_000.0, Mode::Usb, 48_000);
    let (c, half) = channel_of(&usb);
    assert_eq!(c, 7_074_000.0);
    assert!(half >= 2_700.0 + GUARD_HZ - 1.0);
    // R 256's usable width, 104 kHz: a receiver's slice, any of the 14 DDCs
    let w = slice_width(&board, &usb);
    assert!((w - board.width_for_r(RX_R)).abs() < 1.0, "{w}");
    assert_eq!(board.r_for_width(w), Some(RX_R));
    assert!((100_000.0..110_000.0).contains(&w), "{w}");
    // CW: the channel is on the tone's side of the dial
    let cw = spec(7_030_000.0, Mode::Cwu, 48_000);
    assert_eq!(channel_of(&cw).0, 7_030_000.0 - 600.0);
    // I/Q at 384 kHz: a slice that holds it
    let iq = spec(7_100_000.0, Mode::Iq, 384_000);
    let wi = slice_width(&board, &iq);
    assert!(wi >= 384_000.0, "{wi}");
    assert!(board.r_for_width(wi).unwrap() < RX_R);
    // what still fits: a retune inside the usable part stays local
    assert!(fits(&usb, 7_074_000.0, w));
    assert!(fits(&spec(7_074_000.0 + 45_000.0, Mode::Usb, 48_000), 7_074_000.0, w));
    assert!(!fits(&spec(7_074_000.0 + 50_000.0, Mode::Usb, 48_000), 7_074_000.0, w));
    // centres: on 100 Hz, within what the box tunes
    assert_eq!(slice_center(7_074_049.0, &board), 7_074_000.0);
    assert_eq!(slice_center(-5_000.0, &board), 0.0);
    assert_eq!(slice_center(40e6, &board), board.max_center_hz());
}

#[test]
fn levels_are_dbm_at_the_antenna() {
    // An ADC full-scale sine reads ddc_gain in the slice's units: its power there plus the level is the ADC's full
    // scale in dBm, whatever R and the gain step.
    for (r, gain) in [(256u32, 4u32), (128, 4), (43, 2), (511, 6)] {
        let g = kiwioffload::ddc_gain(r, gain as u8);
        let p_db = (20.0 * g.log10()) as f32;
        assert!((p_db + level_db(r, gain, 0.0) - ADC_FS_DBM).abs() < 1e-4, "R {r} gain {gain}");
        assert!((p_db + level_db(r, gain, 3.5) - (ADC_FS_DBM + 3.5)).abs() < 1e-4);
    }
}

#[test]
fn time_base_matches_the_box_map() {
    let m = time_map(TimeSource::Gps);
    for r in [256u32, 64, 18] {
        let tb = time_base(&m, r).unwrap();
        for k in [0u64, 1, 130_207, 9_999_999] {
            let rtick = 900_000_000u64;
            let ours = tb.utc_ns((rtick + 2 * r as u64 * k) as f64);
            let theirs = m.sample_utc_ns(rtick, r, k).unwrap();
            assert!((ours - theirs).abs() <= 1, "R {r} k {k}: {ours} vs {theirs}");
        }
    }
    assert!(time_base(&time_map(TimeSource::None), 256).is_none());
}

#[test]
fn a_slice_carries_a_receiver_to_audio_at_the_right_level_and_time() {
    let dial = 7_074_000.0;
    let (mut b, sink, m, status) = one(spec(dial, Mode::Usb, 48_000));
    // asked: slice 5, round the dial, R 256's width, 12 bits
    let log = m.log.borrow().clone();
    assert_eq!(log.len(), 1, "{log:?}");
    assert!(log[0].starts_with("set 5 7074000 104"), "{log:?}");
    b.publish();
    assert_eq!(status.lock().phase, Phase::Connecting);
    // the box makes it; time frames from GPS
    b.event(active(5, 1, RX_R, dial), Some(&m));
    b.event(Event::Time(time_map(TimeSource::Gps)), Some(&m));
    // a carrier 1 kHz up, amplitude 0.01 of the slice's full scale: -40 dB there
    let amp = 0.01;
    let frames = feed_tone(&mut b, &sink, 5, RX_R, dial, dial + 1_000.0, amp, 2.0, 0);
    assert!(frames.len() >= 80, "{} frames", frames.len());
    let want = -40.0 + level_db(RX_R, 4, 0.0);
    let late = &frames[frames.len() / 2..];
    let got = late.iter().map(|f| f.signal_db).sum::<f32>() / late.len() as f32;
    eprintln!("signal {got:.2} dBm (want {want:.2}); {} frames, rate {}", frames.len(), frames[0].rate);
    assert!((got - want).abs() < 0.2, "{got} vs {want}");
    // the audio: a 1 kHz tone
    let f = late.last().unwrap();
    let x = &f.samples;
    let crossings = x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f64;
    let hz = crossings / (x.len() as f64 / f.rate as f64);
    assert!((hz - 1_000.0).abs() < 60.0, "{hz} Hz");
    // dated from the box's map, 20 ms apart
    let t: Vec<u64> = frames.iter().map(|f| f.utc_ns.expect("utc")).collect();
    for w in t.windows(2).skip(1) {
        assert_eq!(w[1] - w[0], 20_000_000);
    }
    b.publish();
    let s = status.lock().clone();
    assert_eq!(s.phase, Phase::Live);
    assert_eq!(s.slice_center_hz, dial);
    assert!((s.slice_rate - ADC / 512.0).abs() < 1e-6, "{}", s.slice_rate);
    assert_eq!(s.slice_bits, 12);
    assert_eq!(s.time_source, "");
    assert_eq!(s.receivers, 1);
}

#[test]
fn a_retune_stays_local_until_it_leaves_the_slice() {
    let dial = 14_074_000.0;
    let (mut b, sink, m, _) = one(spec(dial, Mode::Usb, 48_000));
    b.event(active(5, 1, RX_R, dial), Some(&m));
    let _ = feed_tone(&mut b, &sink, 5, RX_R, dial, dial + 1_000.0, 0.01, 0.2, 0);
    // 30 kHz up: inside the 104 kHz slice, nothing asked of the box
    b.command(Cmd::Spec { id: 1, keep: false, spec: Box::new(spec(dial + 30_000.0, Mode::Usb, 48_000)) }, Some(&m));
    b.slices(&m);
    assert_eq!(m.log.borrow().len(), 1, "{:?}", m.log.borrow());
    // and the tone there is heard, from the same slice
    let frames = feed_tone(&mut b, &sink, 5, RX_R, dial, dial + 31_000.0, 0.01, 1.0, 30_000);
    let got =
        frames[frames.len() / 2..].iter().map(|f| f.signal_db).sum::<f32>() / (frames.len() - frames.len() / 2) as f32;
    assert!((got - (-40.0 + level_db(RX_R, 4, 0.0))).abs() < 0.3, "{got}");
    // 200 kHz up: the slice moves (once the move gap has passed)
    b.command(Cmd::Spec { id: 1, keep: false, spec: Box::new(spec(dial + 200_000.0, Mode::Usb, 48_000)) }, Some(&m));
    std::thread::sleep(MOVE_GAP + Duration::from_millis(10));
    b.slices(&m);
    let log = m.log.borrow().clone();
    assert_eq!(log.last().unwrap(), "retune 5 14274000", "{log:?}");
    // the box confirms it (its next configuration): the feed's centre follows from that configuration's samples
    b.event(active(5, 2, RX_R, dial + 200_000.0), Some(&m));
    assert_eq!(b.rxs[&1].centers[&2], dial + 200_000.0);
    // to I/Q at 384 kHz: a wider slice (set again, not a retune)
    b.command(Cmd::Spec { id: 1, keep: false, spec: Box::new(spec(dial + 200_000.0, Mode::Iq, 384_000)) }, Some(&m));
    std::thread::sleep(MOVE_GAP + Duration::from_millis(10));
    b.slices(&m);
    let last = m.log.borrow().last().unwrap().clone();
    assert!(last.starts_with("set 5 14274000 38"), "{last}");
}

#[test]
fn a_refused_slice_ends_the_receiver_until_resumed_and_a_removed_one_goes() {
    let (mut b, _sink, m, status) = one(spec(3_573_000.0, Mode::Usb, 48_000));
    b.event(
        Event::Slice(SliceMsg {
            slice: 5,
            ddc: None,
            rel: 0,
            status: SliceStatus::Refused,
            r: 0,
            gain: 0,
            lanes: false,
            bits: 0,
            freq_hz: 0.0,
            fs: 0.0,
            msg: "over budget: 80.1 + 3.2 > 84 Mbit/s".into(),
        }),
        Some(&m),
    );
    b.publish();
    let s = status.lock().clone();
    assert_eq!(s.phase, Phase::Ended);
    assert!(s.message.contains("over budget"), "{}", s.message);
    // not asked again by itself
    b.slices(&m);
    assert_eq!(m.log.borrow().len(), 1);
    // resumed: asked again
    b.command(Cmd::Resume(1), Some(&m));
    b.slices(&m);
    assert_eq!(m.log.borrow().len(), 2, "{:?}", m.log.borrow());
    // removed: its slice deleted
    b.command(Cmd::Remove(1), Some(&m));
    assert_eq!(m.log.borrow().last().unwrap(), "delete 6");
    assert!(b.rxs.is_empty());
}

#[test]
fn waiting_on_another_host_says_who() {
    let (mut b, _sink, _m, status) = one(spec(7e6, Mode::Usb, 48_000));
    b.wait = Some(waiting(Phase::Busy, "in use by krec (192.168.9.20:51234)".into(), BUSY_RECHECK));
    b.publish();
    let s = status.lock().clone();
    assert_eq!(s.phase, Phase::Busy);
    assert_eq!(s.message, "in use by krec (192.168.9.20:51234)");
    assert!(s.retry_ms > now_ms() + 10_000);
    // (the same state again: no change reported)
    let before = s.clone();
    b.publish();
    assert_eq!(*status.lock(), before);
}

#[test]
fn a_pane_inside_the_slice_draws_from_it_wider_ones_from_the_box_rows() {
    let dial = 7_100_000.0;
    let (mut b, sink, m, _) = one(spec(dial, Mode::Am, 48_000));
    b.event(active(5, 1, RX_R, dial), Some(&m));
    let vs = ViewSink::new(Arc::new(tokio::sync::Notify::new()));
    let view =
        ViewSpec { center_hz: dial, span_hz: 40_000.0, width_px: 400, line_rate: 30, peak: false, allow_ddc: true };
    b.command(Cmd::View { rx: 1, view: 9, v: Some((view.clone(), vs.clone())) }, Some(&m));
    assert!(!b.wants_rows());
    // a carrier 5 kHz up at -40 dB in the slice's units
    let _ = feed_tone(&mut b, &sink, 5, RX_R, dial, dial + 5_000.0, 0.01, 0.6, 0);
    let line = vs.line.lock().clone().expect("a line");
    let info = vs.info.lock().clone();
    assert_eq!(info.source, wire::pb::SpectrumSource::Kiwi as i32);
    let (k, top) = line.db.iter().enumerate().fold((0, f32::MIN), |a, (i, &d)| if d > a.1 { (i, d) } else { a });
    let hz = line.first_px_hz + k as f64 * line.hz_per_px;
    let want = -40.0 + level_db(RX_R, 4, 0.0);
    eprintln!("pane: peak {top:.2} dBm at {hz:.0} Hz (want {want:.2} at {:.0})", dial + 5_000.0);
    assert!((hz - (dial + 5_000.0)).abs() <= line.hz_per_px, "{hz}");
    // (a Hann window: a carrier between bins reads up to 1.4 dB low)
    assert!(top <= want + 0.1 && top >= want - 1.5, "{top} vs {want}");
    // a pane wider than the slice: the box's whole-band rows
    let wide = ViewSpec { span_hz: 2_000_000.0, ..view };
    b.command(Cmd::View { rx: 1, view: 9, v: Some((wide, vs.clone())) }, Some(&m));
    assert!(b.wants_rows());
    let header = kiwioffload::WfHeader {
        seq: 1,
        snap_id: 0,
        flags: 1,
        nbins: 8192,
        db0_x10: -1400,
        step_x100: 50,
        base_seq: 0,
        nbytes: 8192,
    };
    let mut codes = vec![60u8; 8192]; // -110 dBFS
    let bin = ADC / 2.0 / 8192.0;
    codes[(dial / bin).round() as usize] = 160; // -60 dBFS
    std::thread::sleep(Duration::from_millis(40));
    b.event(Event::Waterfall { header, codes }, Some(&m));
    let line = vs.line.lock().clone().unwrap();
    let top = line.db.iter().copied().fold(f32::MIN, f32::max);
    assert!((top - (-60.0 + ADC_FS_DBM)).abs() < 0.01, "{top}");
    assert!(line.hz_per_px > 4_000.0);
    // the raw snapshots, once they come, draw it instead (this server's FFT): a sine at a quarter of the 14-bit ADC's
    // full scale (-12 dBFS) on 7.1 MHz
    let k = (dial / (ADC / 16_384.0)).round() as usize;
    let f = k as f64 * ADC / 16_384.0;
    let samples: Vec<i16> =
        (0..16_384).map(|i| (2048.0 * (TAU * k as f64 * i as f64 / 16_384.0).sin()).round() as i16).collect();
    std::thread::sleep(Duration::from_millis(40));
    b.event(Event::Snapshot { id: 1, samples: samples.clone() }, Some(&m));
    let line = vs.line.lock().clone().unwrap();
    let (i, top) = line.db.iter().enumerate().fold((0, f32::MIN), |a, (i, &d)| if d > a.1 { (i, d) } else { a });
    let hz = line.first_px_hz + i as f64 * line.hz_per_px;
    assert!((top - (-12.04 + ADC_FS_DBM)).abs() < 0.1, "{top}");
    assert!((hz - f).abs() <= line.hz_per_px, "{hz} vs {f}");
    assert!((vs.info.lock().rbw_hz - 2.0 * ADC / 16_384.0).abs() < 1.0);
    // and the rows no longer do
    let before = line.tick;
    std::thread::sleep(Duration::from_millis(40));
    b.event(Event::Waterfall { header, codes: vec![60u8; 8192] }, Some(&m));
    assert_eq!(vs.line.lock().clone().unwrap().tick, before);
}

#[test]
fn a_zoomed_pane_draws_from_the_box_web_waterfall_while_its_rows_come() {
    let dial = 7_100_000.0;
    let (mut b, _sink, m, _) = one(spec(dial, Mode::Am, 48_000));
    b.event(active(5, 1, RX_R, dial), Some(&m));
    let vs = ViewSink::new(Arc::new(tokio::sync::Notify::new()));
    // zoomed in on 14.074 MHz, away from the slice on 40 m
    let view = ViewSpec {
        center_hz: 14_074_000.0,
        span_hz: 50_000.0,
        width_px: 500,
        line_rate: 30,
        peak: false,
        allow_ddc: true,
    };
    b.command(Cmd::View { rx: 1, view: 9, v: Some((view, vs.clone())) }, Some(&m));
    assert!(b.wants_rows());
    // a web waterfall row: -110 dBFS, a carrier at -60 dBFS on pixel 260 (100 Hz a pixel), 49 Hz detail
    let (f0, f1) = (14_049_000.0, 14_099_000.0);
    let mut levels = vec![-110.0f32; 500];
    levels[260] = -60.0;
    levels[0] = f32::NAN;
    let v = b.rxs.get_mut(&1).unwrap().views.get_mut(&9).unwrap();
    assert!(v.span_row(f0, f1, &levels, ADC_FS_DBM, 49.0));
    let line = vs.line.lock().clone().unwrap();
    let (i, top) = line.db.iter().enumerate().fold((0, f32::MIN), |a, (i, &d)| if d > a.1 { (i, d) } else { a });
    let hz = line.first_px_hz + i as f64 * line.hz_per_px;
    assert!((top - (-60.0 + ADC_FS_DBM)).abs() < 0.01, "{top}");
    assert!((hz - (f0 + 260.5 * 100.0)).abs() <= line.hz_per_px, "{hz}");
    assert!((vs.info.lock().rbw_hz - 100.0).abs() < 0.01, "(the detail, no finer than a pixel)");
    // while its rows come, the full band's snapshots leave the pane to it
    b.kweb.pane = Some((1, 9));
    b.kweb.last_row = Some(Instant::now());
    let before = line.tick;
    std::thread::sleep(Duration::from_millis(40));
    b.event(Event::Snapshot { id: 1, samples: vec![0i16; 16_384] }, Some(&m));
    assert_eq!(vs.line.lock().clone().unwrap().tick, before);
    // and draw it again once they stop
    b.kweb.last_row = Some(Instant::now() - KWEB_FRESH);
    b.event(Event::Snapshot { id: 2, samples: vec![1i16; 16_384] }, Some(&m));
    assert!(vs.line.lock().clone().unwrap().tick > before);
}

#[test]
fn boxes_share_one_link_by_address() {
    let t = target();
    assert_eq!(t.key(), "192.0.2.9:9073");
    let v6 = BoxTarget { host: "2001:db8::9".into(), ..target() };
    assert_eq!(v6.key(), "[2001:db8::9]:9073");
    let boxes = Boxes::new();
    assert!(!boxes.attached(&t.key()));
}

/// Against a real box (HL2TRX_KIWI_LIVE=host[:port]): a receiver on it for 6 s, its status and audio.
#[test]
#[ignore]
fn live_box() {
    let Ok(addr) = std::env::var("HL2TRX_KIWI_LIVE") else { return };
    let a = kiwioffload::Address::parse(&addr).unwrap();
    let t =
        BoxTarget { box_id: 0, label: "live".into(), host: a.host, port: a.port, web_port: a.web_port, cal_db: 0.0 };
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let (s1, s2) = (seen.clone(), seen.clone());
    let boxes = Boxes::with_hooks(
        Arc::new(move |k, on| s1.lock().push(format!("attached {k} {on}"))),
        Arc::new(move |_, k, i| s2.lock().push(format!("info {k} ddcs {} in use {}", i.host_ddcs, i.host_ddcs_in_use))),
    );
    let sink = AudioSink::new(Arc::new(tokio::sync::Notify::new()));
    let rx = KiwiRx::start(
        &boxes,
        t.clone(),
        spec(9_090_000.0 / 10.0, Mode::Am, 48_000),
        false,
        sink.clone(),
        Arc::default(),
        Demod::Server,
    );
    let mut frames = Vec::new();
    let vs = ViewSink::new(Arc::new(tokio::sync::Notify::new()));
    let mut zoom_lines = Vec::new();
    for i in 0..60 {
        std::thread::sleep(Duration::from_millis(100));
        frames.extend(sink.frames.lock().drain(..));
        if i % 10 == 9 {
            eprintln!("{:?}", rx.status.lock());
        }
        if i == 30 {
            rx.set(spec(7_074_000.0, Mode::Usb, 48_000), false);
            // a pane zoomed on 20 m: the box's web waterfall
            let view = ViewSpec {
                center_hz: 14_074_000.0,
                span_hz: 50_000.0,
                width_px: 500,
                line_rate: 10,
                peak: false,
                allow_ddc: true,
            };
            rx.set_view(9, Some((view, vs.clone())));
        }
        if i > 30
            && let Some(l) = vs.line.lock().clone()
        {
            zoom_lines.push((l.tick, l.first_px_hz, l.hz_per_px, vs.info.lock().rbw_hz));
        }
    }
    zoom_lines.dedup_by_key(|l| l.0);
    eprintln!("zoomed pane: {} lines; last {:?}", zoom_lines.len(), zoom_lines.last());
    let n = frames.len();
    let sig: Vec<f32> = frames.iter().map(|f| f.signal_db).collect();
    eprintln!("{n} frames; signal first {:?} last {:?}", sig.first(), sig.last());
    if let (Some(a), Some(b)) = (frames.first(), frames.last()) {
        eprintln!("utc first {:?} last {:?}; now {}", a.utc_ns, b.utc_ns, now_ms());
    }
    drop(rx);
    eprintln!("{:?}", seen.lock());
    assert!(n > 200, "{n} frames");
    assert!(boxes.attached(&t.key()));
}

/// Live, both ways on one box at once (HL2TRX_KIWI_LIVE=host): the box demodulating and this server, on the same
/// channel: audio from each, and the two signal levels over the same seconds (`KWEB_DBFS_TO_DBM`).
#[test]
#[ignore]
fn live_box_demod() {
    let Ok(addr) = std::env::var("HL2TRX_KIWI_LIVE") else { return };
    let a = kiwioffload::Address::parse(&addr).unwrap();
    let t =
        BoxTarget { box_id: 0, label: "live".into(), host: a.host, port: a.port, web_port: a.web_port, cal_db: 0.0 };
    let boxes = Boxes::new();
    let f = std::env::var("HL2TRX_KIWI_HZ").ok().and_then(|x| x.parse().ok()).unwrap_or(7_074_000.0);
    let mode = if f < 2e6 { Mode::Am } else { Mode::Usb };
    let mut s = spec(f, mode, 48_000);
    s.agc = AgcSpeed::Medium;
    let start = |d| {
        let sink = AudioSink::new(Arc::new(tokio::sync::Notify::new()));
        let rx = KiwiRx::start(&boxes, t.clone(), s.clone(), false, sink.clone(), Arc::default(), d);
        (rx, sink)
    };
    let (bx, bs) = start(Demod::Box);
    let (_sv, ss) = start(Demod::Server);
    let vs = ViewSink::new(Arc::new(tokio::sync::Notify::new()));
    let view = ViewSpec { center_hz: f, span_hz: 50_000.0, width_px: 500, line_rate: 10, peak: false, allow_ddc: true };
    bx.set_view(9, Some((view, vs.clone())));
    std::thread::sleep(Duration::from_secs(4));
    bs.frames.lock().clear();
    ss.frames.lock().clear();
    let (mut b, mut v) = (Vec::new(), Vec::new());
    let mut diffs = Vec::new();
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(500));
        let fb: Vec<AudioFrame> = bs.frames.lock().drain(..).collect();
        let fs: Vec<AudioFrame> = ss.frames.lock().drain(..).collect();
        let avg = |x: &[AudioFrame]| {
            let p: Vec<f32> = x.iter().map(|f| f.signal_db).filter(|d| d.is_finite()).collect();
            10.0 * (p.iter().map(|d| 10f32.powf(d / 10.0)).sum::<f32>() / p.len().max(1) as f32).log10()
        };
        let (pb, ps) = (avg(&fb), avg(&fs));
        if pb.is_finite() && ps.is_finite() {
            diffs.push(pb - ps);
        }
        b.extend(fb);
        v.extend(fs);
    }
    let secs =
        |x: &[AudioFrame]| x.iter().map(|f| f.samples.len() as f64 / f.channels as f64 / f.rate as f64).sum::<f64>();
    diffs.sort_by(f32::total_cmp);
    let med = diffs.get(diffs.len() / 2).copied().unwrap_or(f32::NAN);
    let st = bx.status.lock().clone();
    eprintln!(
        "{f} Hz {mode:?}: box {:.1} s, server {:.1} s of audio in 10 s; box − server signal per half second: median {med:.1} dB, range {:.1}..{:.1}; box: {:?} {:?} src {:?} codec {:?}; pane rbw {:.0}",
        secs(&b),
        secs(&v),
        diffs.first().copied().unwrap_or(f32::NAN),
        diffs.last().copied().unwrap_or(f32::NAN),
        st.phase,
        st.message,
        st.box_source,
        st.box_codec,
        vs.info.lock().rbw_hz
    );
    assert!(secs(&b) > 8.0 && secs(&v) > 8.0);
    if st.phase == Phase::Ended {
        let peak = b.iter().flat_map(|f| f.samples.iter()).fold(0f32, |a, x| a.max(x.abs()));
        eprintln!("box receiver ended: its audio peak {peak}");
        assert_eq!(peak, 0.0, "(nothing heard while kweb has no source for it)");
    }
}
