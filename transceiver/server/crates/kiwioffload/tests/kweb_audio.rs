//! kweb's audio: frames decoded against kweb's own encoders' bytes (data/kweb_audio*.bin: ADPCM and PCM12 exactly as
//! the page's decoder plays them, Opus against libopus's own decode and the encoder's input), the VFO and tune
//! messages against the page's own (data/kweb_vfo_page.txt), and the client against a stand-in kweb in this process:
//! joining with audio, the first status and its VFO, audio in every codec, the meter, tune, vfo (only what changed),
//! notes, the waterfall on the same connection, a tune that would move the free window, the CPU refusing the first
//! VFO, full, refused, not kweb, kweb closing, silence, and leaving.

use kiwioffload::kweb::View;
use kiwioffload::kweb_audio::{
    self, AudioDecoder, AudioFrame, VfoField, parse_audio_header, tune_json, vfo_changes, vfo_json,
};
use kiwioffload::{
    Error, KwebAgc, KwebAudio, KwebAudioEvent, KwebAudioOptions, KwebCodec, KwebMode, NoteKind, Squelch, SquelchKind,
    Stamp, VfoSettings,
};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::Message;
use tungstenite::handshake::server::{Request, Response};

fn data(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// [u32 len][bytes]...
fn frames() -> Vec<Vec<u8>> {
    let d = data("kweb_audio.bin");
    let mut out = Vec::new();
    let mut i = 0;
    while i < d.len() {
        let n = u32::from_le_bytes(d[i..i + 4].try_into().unwrap()) as usize;
        out.push(d[i + 4..i + 4 + n].to_vec());
        i += 4 + n;
    }
    out
}

/// The encoder's input per frame: interleaved int16.
fn inputs() -> Vec<(u8, Vec<i16>)> {
    let d = data("kweb_audio_in.bin");
    let mut out = Vec::new();
    let mut i = 0;
    while i < d.len() {
        let ch = d[i];
        let n = 480 * ch as usize;
        let s = d[i + 1..i + 1 + 2 * n].as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
        out.push((ch, s));
        i += 1 + 2 * n;
    }
    out
}

/// The page's decode per frame: played, chans, rate, t0, planes.
struct Played {
    played: bool,
    chans: usize,
    rate: u32,
    t0: f64,
    planes: Vec<Vec<f32>>,
}

fn page() -> Vec<Played> {
    let d = data("kweb_audio_page.bin");
    let mut out = Vec::new();
    let mut i = 0;
    while i < d.len() {
        if d[i] == 0 {
            out.push(Played { played: false, chans: 0, rate: 0, t0: 0.0, planes: vec![] });
            i += 18;
            continue;
        }
        let chans = d[i + 1] as usize;
        let rate = u32::from_le_bytes(d[i + 2..i + 6].try_into().unwrap());
        let ns = u32::from_le_bytes(d[i + 6..i + 10].try_into().unwrap()) as usize;
        let t0 = f64::from_le_bytes(d[i + 10..i + 18].try_into().unwrap());
        i += 18;
        let mut planes = Vec::new();
        for _ in 0..chans {
            planes.push(d[i..i + 4 * ns].as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect());
            i += 4 * ns;
        }
        out.push(Played { played: true, chans, rate, t0, planes });
    }
    out
}

/// libopus's own float decode of each Opus frame.
fn opus_ref() -> Vec<Vec<f32>> {
    let d = data("kweb_audio_opus.bin");
    let mut out = Vec::new();
    let mut i = 0;
    while i < d.len() {
        let n = u32::from_le_bytes(d[i..i + 4].try_into().unwrap()) as usize;
        out.push(d[i + 4..i + 4 + 4 * n].as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect());
        i += 4 + 4 * n;
    }
    out
}

fn snr_db(want: &[f32], got: &[f32]) -> f64 {
    let (mut s, mut e) = (0f64, 0f64);
    for (a, b) in want.iter().zip(got) {
        s += (*a as f64).powi(2);
        e += (*a as f64 - *b as f64).powi(2);
    }
    10.0 * (s / e.max(1e-30)).log10()
}

fn decode_all() -> Vec<AudioFrame> {
    let mut d = AudioDecoder::new();
    let t = Instant::now();
    frames().iter().map(|f| d.decode(f, t).unwrap()).collect()
}

#[test]
fn frames_as_kweb_encodes_them() {
    let fr = frames();
    let got = decode_all();
    let pg = page();
    let input = inputs();
    let opus = opus_ref();
    assert_eq!((fr.len(), pg.len(), input.len()), (91, 91, 91));
    let mut by_codec = [0; 5];
    let mut k_opus = 0;
    for (k, ((f, g), p)) in fr.iter().zip(&got).zip(&pg).enumerate() {
        let h = parse_audio_header(f).unwrap();
        by_codec[h.codec_id as usize] += 1;
        assert_eq!(g.channels, input[k].0, "frame {k}");
        assert_eq!(g.frames(), if g.codec == KwebCodec::Pcm12 { 240 } else { 480 }, "frame {k}");
        match g.codec {
            KwebCodec::Adpcm | KwebCodec::Pcm12 => {
                // exactly what the page plays, at its rate, with its time
                assert!(p.played, "frame {k}");
                assert_eq!((p.chans, p.rate), (g.channels as usize, g.rate), "frame {k}");
                assert_eq!(p.t0, g.utc(), "frame {k}");
                for (c, plane) in p.planes.iter().enumerate() {
                    let mine: Vec<f32> = g.samples.iter().skip(c).step_by(p.chans).copied().collect();
                    assert_eq!(&mine, plane, "frame {k} channel {c}");
                }
                // ADPCM: the encoder's input to within its quantising (a tone at -12 dBFS; a full-scale square's
                // edges overshoot; frame 8, quiet straight after the square, starts at the largest step and is
                // mostly that step's decay)
                if g.codec == KwebCodec::Adpcm && !g.muted && k != 8 {
                    let x: Vec<f32> = input[k].1.iter().map(|&v| v as f32 / 32768.0).collect();
                    let snr = snr_db(&x, &g.samples);
                    assert!(snr > if (5..=7).contains(&k) || k == 13 { 5.0 } else { 18.0 }, "frame {k}: {snr:.1} dB");
                }
            }
            KwebCodec::Opus | KwebCodec::OpusHq => {
                assert!(!p.played);
                let snr = snr_db(&opus[k_opus], &g.samples);
                assert!(snr > 60.0, "frame {k}: {snr:.1} dB against libopus's own decode");
                k_opus += 1;
            }
        }
    }
    assert_eq!(by_codec, [0, 16, 51, 9, 15]);
    assert_eq!(k_opus, opus.len());
    // the headers as kweb wrote them: GPS stamps (age 254 at most), the system clock, demodulator times, muted,
    // stereo, seq gaps, another VFO's frame
    assert_eq!((got[0].stamp, got[0].gps_age_s, got[0].seq, got[0].missed), (Stamp::Gps, Some(0), 0, 0));
    assert_eq!(got[5].gps_age_s, Some(254));
    assert_eq!((got[9].seq, got[9].missed, got[9].stamp), (10, 1, Stamp::SystemClock));
    assert_eq!((got[10].channels, got[10].codec), (2, KwebCodec::Adpcm));
    assert!(got[14].muted && got[14].samples.iter().all(|&s| s == 0.0));
    assert_eq!(
        (got[15].codec, got[15].rate, got[15].stamp, got[15].gps_age_s),
        (KwebCodec::Pcm12, 12000, Stamp::Demodulator, None)
    );
    assert_eq!((got[20].channels, got[20].codec), (2, KwebCodec::Pcm12));
    assert_eq!((got[54].seq, got[54].missed, got[54].codec), (56, 1, KwebCodec::Opus));
    assert_eq!(got[59].codec, KwebCodec::OpusHq);
    assert_eq!((got[74].channels, got[74].codec), (2, KwebCodec::Opus));
    assert!(got[89].muted && got[89].channels == 1);
    assert_eq!((got[90].vfo, got[90].seq, got[90].missed), (3, 0, 0));
    // the time: 20 ms a frame, from 2026-12-17 08:43:47.220381271 UTC
    assert_eq!((got[0].sec, got[0].nsec / 1000), (1797509027, 220381));
    assert!((got[1].utc() - got[0].utc() - 0.02).abs() < 1e-6);
    // full scale (PCM12 of a square wave) reaches -1.0 and 32767/32768
    assert!(got[23].samples.iter().any(|&s| s <= -0.99) && got[23].samples.iter().all(|&s| (-1.0..1.0).contains(&s)));
}

/// The Opus streams against the encoder's input: the decoded audio is the input 60 samples (2.5 ms) later, the
/// delay [`KwebCodec::delay_s`] takes off, and close to it at 32 and 48 kbit/s.
#[test]
fn opus_follows_its_input_by_the_lookahead() {
    let got = decode_all();
    let input = inputs();
    for (run, min_snr) in [(24..54, 10.0), (59..74, 12.0)] {
        let y: Vec<f32> = run.clone().flat_map(|k| got[k].samples.clone()).collect();
        let x: Vec<f32> =
            run.clone().flat_map(|k| input[k].1.iter().map(|&v| v as f32 / 32768.0).collect::<Vec<_>>()).collect();
        let best = (0..200)
            .max_by(|&a, &b| {
                let c = |d: usize| x[..x.len() - 400].iter().zip(&y[d..]).map(|(a, b)| (a * b) as f64).sum::<f64>();
                c(a).partial_cmp(&c(b)).unwrap()
            })
            .unwrap();
        assert_eq!(best as f64, KwebCodec::Opus.delay_s() * 24000.0, "run {run:?}");
        // after the decoder's start-up
        let snr = snr_db(&x[2000..x.len() - 400], &y[2000 + best..y.len() - 400 + best]);
        assert!(snr > min_snr, "run {run:?}: {snr:.1} dB");
    }
    // PCM12: output k is input 2k - 6 (half-band, centre tap 7): the delay taken off is that
    let y: Vec<f32> = (15..20).flat_map(|k| got[k].samples.clone()).collect();
    let x: Vec<f32> =
        (15..20).flat_map(|k| input[k].1.iter().map(|&v| v as f32 / 32768.0).collect::<Vec<_>>()).collect();
    let snr = snr_db(&(10..y.len()).map(|k| x[2 * k - 6]).collect::<Vec<_>>(), &y[10..]);
    assert!(snr > 25.0, "PCM12 {snr:.1} dB");
    assert_eq!(KwebCodec::Pcm12.delay_s(), -6.0 / 24000.0);
}

#[test]
fn the_messages_the_page_sends() {
    let text = String::from_utf8(data("kweb_vfo_page.txt")).unwrap();
    let mut n = 0;
    for line in text.lines() {
        let (head, json) = line.split_once('\t').unwrap();
        let w: Vec<&str> = head.split(' ').collect();
        let num = |i: usize| w[i].parse::<f64>().unwrap();
        if w[0] == "tune" {
            assert_eq!(tune_json(w[2].parse().unwrap(), (num(1) * 1e3).round()), json, "{head}");
            n += 1;
            continue;
        }
        let id: u8 = w[0].parse().unwrap();
        let b = |i: usize| w[i] == "1";
        let fields: Vec<VfoField> = match w[1] {
            "f" => vec![VfoField::F((num(2) * 1e3).round())],
            "mode" => vec![VfoField::Mode(KwebMode::parse(w[2]).unwrap())],
            "lo" | "hi" => vec![VfoField::Passband(num(2), num(3))],
            "codec" => vec![VfoField::Codec(KwebCodec::parse(w[2]).unwrap())],
            "agc" => vec![VfoField::Agc(KwebAgc::parse(w[2]))],
            "gain" => vec![VfoField::Gain(num(2))],
            "thr" => vec![VfoField::Thr(num(2))],
            "pitch" => vec![VfoField::Pitch(num(2))],
            "hang" => vec![VfoField::Hang(b(2))],
            "nb" => vec![VfoField::Nb(b(2))],
            "deemph" => vec![VfoField::Deemph(b(2))],
            "sql" => vec![VfoField::Sql(num(2))],
            "sqt" => vec![VfoField::Sqt(SquelchKind::parse(w[2]))],
            "sqauto" => vec![VfoField::SqAuto(b(2))],
            "pxx" => vec![VfoField::Pxx(w[2].parse().unwrap())],
            "digi" => {
                // as the client builds it: from a USB VFO with the SNR squelch to the decoder's settings
                let old = VfoSettings {
                    squelch: Squelch { kind: SquelchKind::Snr, ..Squelch::default() },
                    codec: KwebCodec::Opus,
                    ..VfoSettings::default()
                };
                let new =
                    VfoSettings { lo_hz: 100.0, hi_hz: 3100.0, codec: KwebCodec::Pcm12, ..VfoSettings::default() };
                let mut f = vec![VfoField::Mode(KwebMode::Usb)];
                f.extend(vfo_changes(Some(&old), &new));
                f
            }
            "bw" => continue,
            x => panic!("{x}"),
        };
        assert_eq!(vfo_json(id, &fields), json, "{head}");
        n += 1;
    }
    // the passband steps: lo and hi as a pair, as set_vfo sends a passband change
    for line in text.lines().filter(|l| l.contains(" bw ")) {
        let json = line.split_once('\t').unwrap().1;
        let v: Value = serde_json::from_str(json).unwrap();
        let (lo, hi) = (v["lo"].as_f64().unwrap(), v["hi"].as_f64().unwrap());
        let a = VfoSettings::default();
        let fields = vfo_changes(Some(&a), &VfoSettings { lo_hz: lo, hi_hz: hi, ..a });
        assert_eq!(vfo_json(v["id"].as_u64().unwrap() as u8, &fields), json);
        n += 1;
    }
    assert_eq!(n, 115);
}

// ---- a stand-in kweb

#[derive(Default)]
struct Seen {
    uri: String,
    user_agent: String,
    texts: Vec<String>,
    closed_by_client: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// kweb as it is: the listener's VFO, audio, meters, statuses, rows for a view.
    Kweb,
    /// The owner, on the free window, with no band or own receiver offered.
    Owner,
    /// The CPU guard refuses the first VFO: a note, a status without one, waterfalls only.
    CpuBusy,
    Full,
    Silent,
    Refuse,
    NotFound,
    /// Audio, then a close (1000, "kweb restarting").
    CloseAfterAudio,
    /// The first status, then silence.
    StatusOnce,
}

/// The VFO as the stand-in keeps it (what kweb would after the messages it took).
#[derive(Clone)]
struct FakeVfo {
    f: f64,
    mode: String,
    lo: f64,
    hi: f64,
    codec: String,
    agc: String,
    gain: f64,
    sqt: String,
    sql: f64,
}

fn status(mode: Mode, vfo: Option<&FakeVfo>) -> String {
    let owner = mode == Mode::Owner;
    let vfos: Vec<Value> = vfo
        .map(|v| {
            json!({"id":0,"f":v.f,"mode":v.mode,"lo":v.lo,"hi":v.hi,"agc":v.agc,"inwin":true,"codec":v.codec,"ch":1,"gain":format!("{:.0}", v.gain).parse::<f64>().unwrap(),
                   "thr":70,"hang":1,"nb":0,"anf":0,"nr":0,"sqt":v.sqt,"sqauto":0,"sql":v.sql,"pxx":20,"deemph":1,"pitch":600})
        })
        .into_iter()
        .collect();
    let mut sources = vec![
        json!({"key":-1,"name":"free window","fc":7100000.0,"fs":260416.7,"users":1,"state":"active","fixed":false}),
    ];
    if !owner {
        sources
            .push(json!({"key":-2,"name":"20m","fc":14175000.0,"fs":520833.3,"users":0,"state":"idle","fixed":true}));
        sources.push(json!({"key":-100,"name":"my own receiver","fc":0,"fs":65231.0,"users":0,"state":"available"}));
    }
    json!({"t":"status","top":33333300.0,"you":{"id":5,"owner":owner},"users":1,"vfo_max":20,"vfo_per_user":4,
           "ddc":{"state":"active","fc":7100000.0,"fs":260416.7,"R":128,"want_fc":7100000.0,"want_R":128,"want_fs":260416.7,"host":false,"mine":owner,"own":false},
           "src":-1,"view":{"fc":7100000.0,"fs":260416.7,"state":"active"},"sources":sources,"msg":"","presets":[],"vfos":vfos,"along":null,
           "onair_ok":true,"gps":{"valid":true,"fix":"fix","fixes":3,"age":1,"utc":1797509027.5,"tracked":9,"used":7,"adc_hz":66666612.0,"ppm":0.18,"tsrc":3,"sats":[]},
           "cpu":{"idle":60,"reserve":15,"free":41.0,"busy":false,"guard":true},"adc":{"ov":false,"rate":0,"attn":0.0,"fitted":0},
           "zoom_cfg":{"on":true,"min_span":2000}})
    .to_string()
}

const METER: &str = r#"{"t":"m","v":[{"id":0,"level":-98.4,"snr":12.5,"n0":-131.2,"noise":77.0,"m":-98.4,"thr":-200.0,"open":1,"sqt":"off"}]}"#;

struct Fake {
    port: u16,
    seen: Arc<Mutex<Seen>>,
}

fn start(mode: Mode) -> Fake {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let s2 = seen.clone();
    std::thread::spawn(move || {
        let (s, _) = l.accept().unwrap();
        serve(s, mode, s2);
    });
    Fake { port, seen }
}

fn serve(mut s: TcpStream, mode: Mode, seen: Arc<Mutex<Seen>>) {
    match mode {
        Mode::Refuse => {
            let mut b = [0u8; 1024];
            let _ = s.read(&mut b);
            return;
        }
        Mode::NotFound => {
            let mut b = [0u8; 1024];
            let _ = s.read(&mut b);
            let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        }
        _ => {}
    }
    let seen2 = seen.clone();
    let mut ws = tungstenite::accept_hdr(s, move |req: &Request, resp: Response| {
        let mut st = seen2.lock().unwrap();
        st.uri = req.uri().to_string();
        st.user_agent = req.headers().get("User-Agent").map(|v| v.to_str().unwrap().to_string()).unwrap_or_default();
        Ok(resp)
    })
    .unwrap();
    match mode {
        Mode::Full => {
            ws.send(Message::text(r#"{"t":"full","max":10}"#)).unwrap();
            let _ = ws.close(None);
            let _ = ws.flush();
            std::thread::sleep(Duration::from_millis(200));
            return;
        }
        Mode::Silent => {
            std::thread::sleep(Duration::from_millis(1500));
            return;
        }
        _ => {}
    }
    // as kweb's join: put on the default source (zoom_pick's message), the first VFO made (or the CPU's note), the
    // status
    let mut vfo = (mode != Mode::CpuBusy).then(|| FakeVfo {
        f: 7.1e6,
        mode: "usb".into(),
        lo: 50.0,
        hi: 2700.0,
        codec: "adpcm".into(),
        agc: "slow".into(),
        gain: 40.0,
        sqt: "off".into(),
        sql: 6.0,
    });
    ws.send(Message::text(r#"{"t":"zoom","tier":"full","src":-99,"detail_hz":4069.0,"fine":null}"#)).unwrap();
    if mode == Mode::CpuBusy {
        ws.send(Message::text(
            r#"{"t":"note","msg":"the CPU is busy: audio needs ~4.2 %, 1.0 % is free: waterfalls only for now"}"#,
        ))
        .unwrap();
    }
    ws.send(Message::text(status(mode, vfo.as_ref()))).unwrap();
    ws.get_mut().set_read_timeout(Some(Duration::from_millis(10))).unwrap();
    if mode == Mode::StatusOnce {
        let t_end = Instant::now() + Duration::from_secs(3);
        while Instant::now() < t_end {
            match ws.read() {
                Ok(Message::Text(t)) => seen.lock().unwrap().texts.push(t.to_string()),
                Ok(_) => {}
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(_) => break,
            }
        }
        return;
    }
    // the audio: every vector frame (as kweb's net thread writes them, several at a time)
    if vfo.is_some() {
        for f in frames() {
            ws.send(Message::binary(f)).unwrap();
        }
        // and a frame of nonsense: counted, not passed on
        ws.send(Message::binary(vec![0x10, 0, 9, 0])).unwrap();
    }
    if mode == Mode::CloseAfterAudio {
        let _ = ws.close(Some(tungstenite::protocol::CloseFrame {
            code: tungstenite::protocol::frame::coding::CloseCode::Normal,
            reason: "kweb restarting".into(),
        }));
        let _ = ws.flush();
        std::thread::sleep(Duration::from_millis(300));
        return;
    }
    let rows = {
        let d = data("kweb_rows.bin");
        let mut out = Vec::new();
        let mut i = 0;
        while i < d.len() {
            let n = u32::from_le_bytes(d[i..i + 4].try_into().unwrap()) as usize;
            out.push(d[i + 4..i + 4 + n].to_vec());
            i += 4 + n;
        }
        out
    };
    let mut t_status = Instant::now();
    let t_end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < t_end {
        if t_status.elapsed() > Duration::from_millis(200) {
            t_status = Instant::now();
            if ws.send(Message::text(status(mode, vfo.as_ref()))).is_err() {
                return;
            }
            if vfo.is_some() {
                let _ = ws.send(Message::text(METER));
            }
        }
        match ws.read() {
            Ok(Message::Text(t)) => {
                let t = t.to_string();
                seen.lock().unwrap().texts.push(t.clone());
                let v: Value = serde_json::from_str(&t).unwrap();
                match v["t"].as_str().unwrap() {
                    "tune" => {
                        let f = v["f"].as_f64().unwrap();
                        let fv = vfo.get_or_insert(FakeVfo {
                            f,
                            mode: "usb".into(),
                            lo: 50.0,
                            hi: 2700.0,
                            codec: "adpcm".into(),
                            agc: "slow".into(),
                            gain: 40.0,
                            sqt: "off".into(),
                            sql: 6.0,
                        });
                        if (f - 7.1e6).abs() > 100e3 {
                            ws.send(Message::text(r#"{"t":"note","msg":"now on 20m"}"#)).unwrap();
                        }
                        fv.f = f;
                    }
                    "vfo" => {
                        let fv = vfo.get_or_insert(FakeVfo {
                            f: 7.1e6,
                            mode: "usb".into(),
                            lo: 50.0,
                            hi: 2700.0,
                            codec: "adpcm".into(),
                            agc: "slow".into(),
                            gain: 40.0,
                            sqt: "off".into(),
                            sql: 6.0,
                        });
                        if let Some(m) = v["mode"].as_str() {
                            fv.mode = m.into();
                        }
                        if let (Some(lo), Some(hi)) = (v["lo"].as_f64(), v["hi"].as_f64()) {
                            fv.lo = lo;
                            fv.hi = hi;
                        }
                        if let Some(c) = v["codec"].as_str() {
                            // the CPU refuses Opus HQ
                            if c == "opus_hq" {
                                ws.send(Message::text(
                                    r#"{"t":"note","msg":"the CPU is busy: opus_hq needs ~2.5 %, 0.4 % is free"}"#,
                                ))
                                .unwrap();
                            } else {
                                fv.codec = c.into();
                            }
                        }
                        if let Some(a) = v["agc"].as_str() {
                            fv.agc = a.into();
                        }
                        if let Some(g) = v["gain"].as_f64() {
                            fv.gain = g;
                        }
                        if let Some(s) = v["sqt"].as_str() {
                            fv.sqt = s.into();
                        }
                        if let Some(s) = v["sql"].as_f64() {
                            fv.sql = s;
                        }
                    }
                    "view" => {
                        for m in &rows[..10] {
                            ws.send(Message::binary(m.clone())).unwrap();
                        }
                    }
                    _ => {}
                }
                // kweb's answer to a command: the status at once
                ws.send(Message::text(status(mode, vfo.as_ref()))).unwrap();
            }
            Ok(Message::Close(_)) => {
                seen.lock().unwrap().closed_by_client = true;
                let _ = ws.flush();
                return;
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => return,
        }
    }
}

fn opts() -> KwebAudioOptions {
    KwebAudioOptions {
        timeout: Duration::from_millis(800),
        data_timeout: Duration::from_secs(1),
        ..KwebAudioOptions::default()
    }
}

fn wait_for<T>(
    rx: &crossbeam_channel::Receiver<KwebAudioEvent>,
    secs: f64,
    mut f: impl FnMut(&KwebAudioEvent) -> Option<T>,
) -> T {
    let t_end = Instant::now() + Duration::from_secs_f64(secs);
    loop {
        let left = t_end.saturating_duration_since(Instant::now());
        let e = rx.recv_timeout(left).expect("timed out waiting for an event");
        if let Some(x) = f(&e) {
            return x;
        }
    }
}

fn texts(f: &Fake) -> Vec<String> {
    f.seen.lock().unwrap().texts.clone()
}

/// Waits until the stand-in has seen n messages.
fn seen_n(f: &Fake, n: usize) {
    let t_end = Instant::now() + Duration::from_secs(3);
    while texts(f).len() < n {
        assert!(Instant::now() < t_end, "the stand-in saw {:?}", texts(f));
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn joins_hears_tunes_and_sets_the_vfo() {
    let fake = start(Mode::Kweb);
    let a = KwebAudio::connect("127.0.0.1", fake.port, opts()).unwrap();
    {
        let st = fake.seen.lock().unwrap();
        assert_eq!(st.uri, "/ws");
        assert!(st.user_agent.starts_with("kiwioffload/"));
    }
    // the first status: the VFO kweb made, its source, the GPS
    let s = a.status().unwrap();
    let v = s.vfo().unwrap();
    assert_eq!((v.f_hz, v.mode, v.codec, v.lo_hz, v.hi_hz), (7.1e6, KwebMode::Usb, KwebCodec::Adpcm, 50.0, 2700.0));
    assert_eq!((s.source_name.as_str(), s.source_fc_hz, s.you, s.vfo_per_user), ("free window", 7.1e6, 5, 4));
    assert_eq!(s.gps.as_ref().unwrap().ppm, 0.18);
    assert_eq!(s.adc_overload, Some(false));
    assert_eq!(s.base.top_hz, 33_333_300.0);
    assert!(!s.base.owner);
    assert_eq!(a.vfo_settings().unwrap(), VfoSettings { codec: KwebCodec::Adpcm, ..VfoSettings::default() });
    // the audio: every frame of VFO 0, decoded as the decoder alone decodes it
    let rx = a.events();
    let want: Vec<AudioFrame> = decode_all().into_iter().filter(|f| f.vfo == 0).collect();
    let mut got = Vec::new();
    let mut meter = None;
    wait_for(&rx, 5.0, |e| {
        match e {
            KwebAudioEvent::Audio(f) => got.push(f.clone()),
            KwebAudioEvent::Meter(m) => meter = Some(m.clone()),
            _ => {}
        }
        (got.len() == want.len() && meter.is_some()).then_some(())
    });
    for (k, (g, w)) in got.iter().zip(&want).enumerate() {
        assert_eq!(
            (&g.samples, g.seq, g.missed, g.codec, g.sec, g.nsec),
            (&w.samples, w.seq, w.missed, w.codec, w.sec, w.nsec),
            "frame {k}"
        );
    }
    let m = meter.unwrap();
    assert_eq!((m.level_dbfs, m.snr_db, m.n0_dbfs, m.open, m.squelch), (-98.4, 12.5, -131.2, true, SquelchKind::Off));
    assert_eq!(a.meter(), Some(m));
    let st = a.audio_stats();
    assert_eq!((st.frames, st.missed, st.other_vfo, st.malformed, st.dropped), (91, 2, 1, 1, 0));

    // tune: the page's message; to 14.074 MHz kweb moves the listener (a note)
    a.tune(7_074_000.4).unwrap();
    a.tune(14.074e6).unwrap();
    let note = wait_for(&rx, 3.0, |e| match e {
        KwebAudioEvent::Note(n) => Some(n.clone()),
        _ => None,
    });
    assert_eq!((note.text.as_str(), note.kind), ("now on 20m", NoteKind::SourceChanged));
    // outside the band: refused here
    assert!(matches!(a.tune(40e6), Err(Error::Invalid(_))));
    assert!(matches!(a.tune(0.0), Err(Error::Invalid(_))));
    assert!(matches!(a.tune(f64::NAN), Err(Error::Invalid(_))));
    seen_n(&fake, 3);

    // the VFO: only what changed; the same again sends nothing
    let lsb = VfoSettings { mode: KwebMode::Lsb, lo_hz: -2800.0, hi_hz: -100.0, ..a.vfo_settings().unwrap() };
    a.set_vfo(&lsb).unwrap();
    a.set_vfo(&lsb).unwrap();
    let mut b = VfoSettings { agc: KwebAgc::Manual, manual_gain_db: 52.5, ..lsb };
    a.set_vfo(&b).unwrap();
    // the squelch: its type with its threshold
    b.squelch = Squelch { kind: SquelchKind::Level, threshold: -95.5, ..b.squelch };
    a.set_vfo(&b).unwrap();
    // a codec the CPU refuses: kweb's note, and its status keeps the old codec, which the client then has
    a.set_vfo(&VfoSettings { codec: KwebCodec::OpusHq, ..b }).unwrap();
    let note = wait_for(&rx, 3.0, |e| match e {
        KwebAudioEvent::Note(n) if n.kind == NoteKind::CpuBusy => Some(n.clone()),
        _ => None,
    });
    assert!(note.text.contains("opus_hq"));
    seen_n(&fake, 7);
    std::thread::sleep(Duration::from_millis(600));
    let kept = a.vfo_settings().unwrap();
    assert_eq!(kept.codec, KwebCodec::Adpcm);
    // what was sent is kept where the status rounds it (gain 52.5 shown as 52 or 53)
    assert_eq!((kept.manual_gain_db, kept.squelch.threshold, kept.mode), (52.5, -95.5, KwebMode::Lsb));
    assert_eq!(a.vfo().unwrap().f_hz, 14.074e6);
    // asked again for Opus HQ: sent again (kweb has refused it once)
    a.set_vfo(&VfoSettings { codec: KwebCodec::OpusHq, ..b }).unwrap();
    // passband out of order: refused here
    assert!(matches!(a.set_vfo(&VfoSettings { lo_hz: 300.0, hi_hz: 200.0, ..b }), Err(Error::Invalid(_))));

    // the waterfall on the same connection
    let v = a.set_view(14.074e6, 50e3, 1000).unwrap();
    assert_eq!(v, View { f0: 14.049e6, f1: 14.099e6, px: 1000 });
    let rows = {
        let mut n = 0;
        wait_for(&rx, 3.0, |e| {
            n += matches!(e, KwebAudioEvent::Row(_)) as u32;
            (n == 10).then_some(n)
        })
    };
    assert_eq!(rows, 10);
    assert_eq!(a.stats().rows, 10);
    a.set_waterfall(false).unwrap();
    a.set_visible(false).unwrap();
    seen_n(&fake, 11);
    let seen = fake.seen.clone();
    drop(a);
    let st = seen.lock().unwrap();
    assert!(st.closed_by_client);
    assert_eq!(
        st.texts,
        [
            r#"{"t":"vis","on":true}"#,
            r#"{"t":"tune","f":7074000,"id":0}"#,
            r#"{"t":"tune","f":14074000,"id":0}"#,
            r#"{"t":"vfo","id":0,"mode":"lsb","lo":-2800,"hi":-100}"#,
            r#"{"t":"vfo","id":0,"agc":"manual","gain":52.5}"#,
            r#"{"t":"vfo","id":0,"sqt":"level","sql":-95.5}"#,
            r#"{"t":"vfo","id":0,"codec":"opus_hq"}"#,
            r#"{"t":"vfo","id":0,"codec":"opus_hq"}"#,
            r#"{"t":"view","wide":{"f0":14049000,"f1":14099000,"px":1000},"narrow":{"f0":0,"f1":0,"px":0}}"#,
            r#"{"t":"wf","on":false}"#,
            r#"{"t":"vis","on":false}"#,
        ]
    );
}

#[test]
fn a_tune_that_would_move_the_free_window_is_refused() {
    let fake = start(Mode::Owner);
    let a = KwebAudio::connect("127.0.0.1", fake.port, KwebAudioOptions { waterfall: false, ..opts() }).unwrap();
    assert_eq!(fake.seen.lock().unwrap().uri, "/ws?nowf");
    assert!(a.status().unwrap().base.owner);
    // inside the free window: fine
    a.tune(7.074e6).unwrap();
    // nothing else covers 10.136 MHz: kweb would move the free window for this owner
    assert!(matches!(a.tune(10.136e6), Err(Error::NotAllowed(_))));
    seen_n(&fake, 2);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(texts(&fake), [r#"{"t":"vis","on":true}"#, r#"{"t":"tune","f":7074000,"id":0}"#]);
    drop(a);
    // allowed: sent
    let fake = start(Mode::Owner);
    let a = KwebAudio::connect("127.0.0.1", fake.port, KwebAudioOptions { move_free_window: true, ..opts() }).unwrap();
    a.tune(10.136e6).unwrap();
    seen_n(&fake, 2);
    assert_eq!(texts(&fake)[1], r#"{"t":"tune","f":10136000,"id":0}"#);
}

#[test]
fn the_cpu_refusing_the_first_vfo() {
    let fake = start(Mode::CpuBusy);
    let a = KwebAudio::connect("127.0.0.1", fake.port, opts()).unwrap();
    // joined, waterfalls only: the note came before the status
    assert!(a.vfo().is_none() && a.vfo_settings().is_none());
    let rx = a.events();
    let note = wait_for(&rx, 2.0, |e| match e {
        KwebAudioEvent::Note(n) => Some(n.clone()),
        _ => None,
    });
    assert_eq!(note.kind, NoteKind::CpuBusy);
    // settings with no VFO: everything (kweb makes one with them)
    a.set_vfo(&VfoSettings { codec: KwebCodec::Pcm12, ..VfoSettings::default() }).unwrap();
    seen_n(&fake, 2);
    assert_eq!(
        texts(&fake)[1],
        r#"{"t":"vfo","id":0,"mode":"usb","lo":50,"hi":2700,"codec":"pcm12","agc":"slow","gain":40,"thr":70,"hang":1,"nb":0,"nbk":8,"sqt":"off","sqauto":0,"sql":6,"pxx":20,"deemph":1,"pitch":600}"#
    );
    // and the status then shows it
    wait_for(&rx, 2.0, |e| match e {
        KwebAudioEvent::Status(s) if s.vfo().is_some() => Some(()),
        _ => None,
    });
    assert_eq!(a.vfo().unwrap().codec, KwebCodec::Pcm12);
}

#[test]
fn full_refused_and_not_kweb() {
    let fake = start(Mode::Full);
    assert_eq!(KwebAudio::connect("127.0.0.1", fake.port, opts()).err(), Some(Error::Full(10)));
    let fake = start(Mode::Refuse);
    assert!(matches!(KwebAudio::connect("127.0.0.1", fake.port, opts()).err(), Some(Error::Refused(_))));
    let fake = start(Mode::NotFound);
    assert_eq!(
        KwebAudio::connect("127.0.0.1", fake.port, opts()).err(),
        Some(Error::NotKweb("HTTP 404 to the WebSocket request".into()))
    );
    let fake = start(Mode::Silent);
    assert_eq!(
        KwebAudio::connect("127.0.0.1", fake.port, opts()).err(),
        Some(Error::NotKweb("no status came after joining".into()))
    );
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    assert!(matches!(KwebAudio::connect("127.0.0.1", port, opts()).err(), Some(Error::Unreachable(_))));
}

#[test]
fn kweb_closing_and_going_quiet() {
    let fake = start(Mode::CloseAfterAudio);
    let a = KwebAudio::connect("127.0.0.1", fake.port, opts()).unwrap();
    let mut n = 0;
    let why = wait_for(&a.events(), 5.0, |e| match e {
        KwebAudioEvent::Audio(_) => {
            n += 1;
            None
        }
        KwebAudioEvent::Closed(e) => Some(e.clone()),
        _ => None,
    });
    assert_eq!(n, 90);
    assert_eq!(why, Error::Closed("kweb restarting".into()));
    assert_eq!(a.tune(7.074e6).err(), Some(Error::Closed("kweb restarting".into())));
    assert_eq!(a.set_vfo(&VfoSettings::default()).err(), Some(Error::Closed("kweb restarting".into())));

    let fake = start(Mode::StatusOnce);
    let a = KwebAudio::connect("127.0.0.1", fake.port, opts()).unwrap();
    let why = wait_for(&a.events(), 5.0, |e| match e {
        KwebAudioEvent::Closed(e) => Some(e.clone()),
        _ => None,
    });
    assert_eq!(why, Error::Closed("nothing from kweb for 1 s".into()));
}

#[test]
fn the_frame_header_layout() {
    // field by field, as Server::audio writes it
    let f = &frames()[9];
    let h = parse_audio_header(f).unwrap();
    assert_eq!((h.vfo, h.codec_id, h.flags, h.seq, h.samples), (0, 1, 8, 10, 480));
    assert_eq!((h.stamp(), h.gps_age, h.channels(), h.muted()), (Stamp::SystemClock, 255, 1, false));
    assert_eq!(&f[21..24], &[0, 0, 0]);
    assert_eq!(f.len(), kweb_audio::AUDIO_HEADER + 4 + 240);
    assert!(parse_audio_header(&f[..23]).is_none());
    let mut g = f.clone();
    g[0] = 1;
    assert!(parse_audio_header(&g).is_none());
}
