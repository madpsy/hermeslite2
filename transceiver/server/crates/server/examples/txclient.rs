//! A command-line transmit test: takes a radio on /ws/rx (with a 48 kHz PCM receiver on the TX frequency), keys on
//! /ws/tx and streams audio in real time with lease renewals, prints the transmitter's status, and saves what the
//! receiver heard. With loopback (the default) nothing is radiated: the receiver hears the DAC samples.
//!
//! `cargo run --example txclient -- <radio id> <MHz> <source> [seconds]`
//! source: a WAV file (16-bit, 48 kHz mono), `tone:<Hz>`, `two:<Hz>,<Hz>`, or `silence`.
//! Environment: URL (ws://127.0.0.1:8073), MODE (usb lsb digu digl am fm), PROFILE (full dx data), LOOPBACK (1),
//! DRIVE (dB, −20), DRIVE4 (15), PA (1), TUNE (1: a carrier, no audio), OUT (a WAV path for the received audio),
//! STOP_RENEW (seconds: stop renewing the lease then, to test the cut), LISTEN (another radio's id: a receiver there
//! too, under another session; its audio to OUT2).

use futures_util::{SinkExt, StreamExt};
use std::time::Duration;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};
use wire::Message as _;
use wire::pb::{self, client_message::Msg as C, server_message::Msg as S};

fn frame(req_id: u32, m: C) -> Message {
    let mut out = vec![wire::TYPE_CONTROL, 2];
    pb::ClientMessage { req_id, msg: Some(m) }.encode(&mut out).unwrap();
    Message::Binary(out.into())
}

fn env(k: &str, d: &str) -> String {
    std::env::var(k).unwrap_or(d.into())
}

fn wav_read(path: &str) -> Vec<f32> {
    let b = std::fs::read(path).expect("read WAV");
    let mut i = 12;
    while i + 8 <= b.len() {
        let id = &b[i..i + 4];
        let n = u32::from_le_bytes(b[i + 4..i + 8].try_into().unwrap()) as usize;
        if id == b"data" {
            return b[i + 8..(i + 8 + n).min(b.len())]
                .chunks_exact(2)
                .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32_768.0)
                .collect();
        }
        i += 8 + n + (n & 1);
    }
    panic!("no data chunk in {path}");
}

fn wav_write(path: &str, x: &[i16], channels: u16) {
    let mut o = Vec::new();
    let n = (x.len() * 2) as u32;
    o.extend_from_slice(b"RIFF");
    o.extend_from_slice(&(36 + n).to_le_bytes());
    o.extend_from_slice(b"WAVEfmt ");
    o.extend_from_slice(&16u32.to_le_bytes());
    o.extend_from_slice(&1u16.to_le_bytes());
    o.extend_from_slice(&channels.to_le_bytes());
    o.extend_from_slice(&48_000u32.to_le_bytes());
    o.extend_from_slice(&(96_000 * channels as u32).to_le_bytes());
    o.extend_from_slice(&(2 * channels).to_le_bytes());
    o.extend_from_slice(&16u16.to_le_bytes());
    o.extend_from_slice(b"data");
    o.extend_from_slice(&n.to_le_bytes());
    for v in x {
        o.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, o).unwrap();
}

async fn connect(
    url: &str,
    proto: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    let mut req = url.into_client_request().unwrap();
    req.headers_mut().insert("Sec-WebSocket-Protocol", proto.parse().unwrap());
    tokio_tungstenite::connect_async(req).await.expect("connect").0
}

fn show(t: &pb::TxStatus, at: f32) {
    println!(
        "{at:5.2}s ptt {} tune {} keyed {} [{}] fwd {:.2} W rev {:.2} W swr {} {:.1} °C {:.2} A | mic {:.1} exp {:.1} lev {:+.1} comp {:.1} clip {:.1} alc {:.1} out {:.1} dBFS | starved {} {}{}{}{}",
        t.ptt as u8,
        t.tune as u8,
        t.keyed as u8,
        t.radio_state,
        t.fwd_w,
        t.rev_w,
        t.swr.map(|s| format!("{s:.2}")).unwrap_or("-".into()),
        t.temp_c,
        t.current_a,
        t.mic_dbfs,
        t.expander_db,
        t.leveller_db,
        t.compressor_db,
        t.clip_db,
        t.alc_db,
        t.out_dbfs,
        t.starved,
        if t.refused.is_empty() { String::new() } else { format!(" REFUSED: {}", t.refused) },
        if t.reason.is_empty() { String::new() } else { format!(" reason: {}", t.reason) },
        if t.warning.is_empty() { String::new() } else { format!(" warning: {}", t.warning) },
        if t.faults.is_empty() { String::new() } else { format!(" faults: {:?}", t.faults) },
    );
}

#[tokio::main]
async fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let radio: u32 = a.first().and_then(|s| s.parse().ok()).expect("radio id");
    let mhz: f64 = a.get(1).and_then(|s| s.parse().ok()).expect("MHz");
    let source = a.get(2).cloned().unwrap_or("tone:1000".into());
    let secs: f32 = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(4.0);
    let base = env("URL", "ws://127.0.0.1:8073");
    let mode = match env("MODE", "usb").as_str() {
        "lsb" => pb::TxModeKind::TxLsb,
        "digu" => pb::TxModeKind::TxDigu,
        "digl" => pb::TxModeKind::TxDigl,
        "am" => pb::TxModeKind::TxAm,
        "fm" => pb::TxModeKind::TxFm,
        "cw" => pb::TxModeKind::TxCw,
        _ => pb::TxModeKind::TxUsb,
    };
    // MODE=cw: the source is the text sent ("cw:VVV VVV"), at WPM; the over is the text's (`secs` the longest).
    let cw_text = source.strip_prefix("cw:").map(str::to_string);
    let profile = match env("PROFILE", "full").as_str() {
        "dx" => pb::TxProfile::ProfileDx,
        "essb" => pb::TxProfile::ProfileEssb,
        "ragchew" => pb::TxProfile::ProfileRagchew,
        "contest" => pb::TxProfile::ProfileContest,
        "data" => pb::TxProfile::ProfileData,
        _ => pb::TxProfile::ProfileFull,
    };
    let loopback = env("LOOPBACK", "1") == "1";
    let tune = env("TUNE", "0") == "1";
    let stop_renew: Option<f32> = std::env::var("STOP_RENEW").ok().and_then(|s| s.parse().ok());
    // (the server issues the session on /ws/rx's Welcome; /ws/tx presents it, so both are the same user)
    // SESSION_FILE: the session kept between runs (hex), so one run after another is the same user (its radio held
    // for it a minute after it goes, the next run takes it straight back).
    let session_file = std::env::var("SESSION_FILE").ok();
    let mut session = session_file
        .as_ref()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|h| {
            (0..h.trim().len())
                .step_by(2)
                .map(|i| u8::from_str_radix(h.trim().get(i..i + 2)?, 16).ok())
                .collect::<Option<Vec<u8>>>()
        })
        .unwrap_or_else(|| vec![0x7e; 16]);

    // The audio to send.
    let n = (secs * 48_000.0) as usize;
    let audio: Vec<f32> = if let Some(f) = source.strip_prefix("tone:") {
        let f: f32 = f.parse().unwrap();
        (0..n).map(|i| 0.5 * (2.0 * std::f32::consts::PI * f * i as f32 / 48_000.0).sin()).collect()
    } else if let Some(fs) = source.strip_prefix("two:") {
        let v: Vec<f32> = fs.split(',').map(|s| s.parse().unwrap()).collect();
        (0..n)
            .map(|i| v.iter().map(|f| 0.25 * (2.0 * std::f32::consts::PI * f * i as f32 / 48_000.0).sin()).sum())
            .collect()
    } else if source == "silence" || cw_text.is_some() {
        vec![0.0; n]
    } else {
        wav_read(&source)
    };

    // /ws/rx: take the radio, a receiver on the TX frequency.
    let mut rx = connect(&format!("{base}/ws/rx"), wire::SUBPROTOCOL_RX).await;
    // AS_SESSION: run as a saved session (its id): the same user as its pages, sharing their radio.
    let as_session = env("AS_SESSION", "");
    rx.send(frame(
        1,
        C::Hello(pb::Hello {
            client: "txclient".into(),
            session: session.clone(),
            profile: as_session,
            ..Default::default()
        }),
    ))
    .await
    .unwrap();
    rx.send(frame(2, C::RadioTake(pb::RadioTake { radio_id: radio }))).await.unwrap();
    let rx_mode = match mode {
        pb::TxModeKind::TxLsb | pb::TxModeKind::TxDigl => pb::Mode::Lsb,
        pb::TxModeKind::TxAm => pb::Mode::Am,
        pb::TxModeKind::TxFm => pb::Mode::Fm,
        _ => pb::Mode::Usb,
    };
    let rx_mode = if env("RXMODE", "") == "iq" { pb::Mode::Iq } else { rx_mode };
    let channels: u16 = if rx_mode == pb::Mode::Iq { 2 } else { 1 };
    let (lo, hi) = match rx_mode {
        pb::Mode::Iq => (-20_000, 20_000),
        pb::Mode::Lsb => (-6_000, -30),
        pb::Mode::Usb => (30, 6_000),
        _ => (-10_000, 10_000),
    };
    let mut got: Vec<i16> = Vec::new();
    let t0 = Instant::now();
    loop {
        let Some(Ok(Message::Binary(b))) = rx.next().await else { panic!("rx socket closed") };
        if b[0] != 1 {
            continue;
        }
        match pb::ServerMessage::decode(&b[2..]).unwrap().msg {
            Some(S::Welcome(w)) => {
                session = w.session;
                if let Some(f) = &session_file {
                    let _ = std::fs::write(f, session.iter().map(|b| format!("{b:02x}")).collect::<String>());
                }
            }
            Some(S::RadioBound(r)) => {
                println!("bound to radio {}", r.radio_id);
                let params = pb::ReceiverParams {
                    freq_mhz: Some((mhz * 1e9) as i64),
                    mode: Some(rx_mode as i32),
                    low_hz: Some(lo),
                    high_hz: Some(hi),
                    agc: Some(pb::Agc { speed: pb::RxAgc::Off as i32, gain_db: Some(0.0), ..Default::default() }),
                    ..Default::default()
                };
                let audio =
                    pb::AudioSubscribe { codec: pb::Codec::PcmS16le as i32, sample_rate: 48_000, ..Default::default() };
                rx.send(frame(
                    3,
                    C::ReceiverCreate(pb::ReceiverCreate {
                        client_ref: 1,
                        params: Some(params),
                        audio: Some(audio),
                        ubersdr: None,
                        kiwi: None,
                        radio: None,
                        usb: None,
                    }),
                ))
                .await
                .unwrap();
                break;
            }
            Some(S::Error(e)) => panic!("take: {}", e.message),
            _ => {}
        }
        if t0.elapsed() > Duration::from_secs(10) {
            panic!("no radio bound");
        }
    }

    // A second radio listening over the air (another user).
    let mut got2: Vec<i16> = Vec::new();
    let mut rx2 = None;
    if let Some(id2) = std::env::var("LISTEN").ok().and_then(|s| s.parse::<u32>().ok()) {
        let mut w = connect(&format!("{base}/ws/rx"), wire::SUBPROTOCOL_RX).await;
        w.send(frame(
            1,
            C::Hello(pb::Hello { client: "txclient-listen".into(), session: vec![0x3c; 16], ..Default::default() }),
        ))
        .await
        .unwrap();
        w.send(frame(2, C::RadioTake(pb::RadioTake { radio_id: id2 }))).await.unwrap();
        loop {
            let Some(Ok(Message::Binary(b))) = w.next().await else { panic!("listen socket closed") };
            if b[0] != 1 {
                continue;
            }
            match pb::ServerMessage::decode(&b[2..]).unwrap().msg {
                Some(S::RadioBound(_)) => break,
                Some(S::Error(e)) => panic!("listen take: {}", e.message),
                _ => {}
            }
        }
        let params = pb::ReceiverParams {
            freq_mhz: Some((mhz * 1e9) as i64),
            mode: Some(rx_mode as i32),
            low_hz: Some(lo),
            high_hz: Some(hi),
            agc: Some(pb::Agc { speed: pb::RxAgc::Off as i32, gain_db: Some(60.0), ..Default::default() }),
            ..Default::default()
        };
        let audio = pb::AudioSubscribe { codec: pb::Codec::PcmS16le as i32, sample_rate: 48_000, ..Default::default() };
        w.send(frame(
            3,
            C::ReceiverCreate(pb::ReceiverCreate {
                client_ref: 1,
                params: Some(params),
                audio: Some(audio),
                ubersdr: None,
                kiwi: None,
                radio: None,
                usb: None,
            }),
        ))
        .await
        .unwrap();
        println!("listening on radio {id2} too");
        tokio::time::sleep(Duration::from_millis(1500)).await;
        rx2 = Some(w);
    }

    // /ws/tx.
    let mut tx = connect(&format!("{base}/ws/tx"), wire::SUBPROTOCOL_TX).await;
    tx.send(frame(
        1,
        C::Hello(pb::Hello { client: "txclient".into(), session: session.clone(), ..Default::default() }),
    ))
    .await
    .unwrap();
    let settings = pb::TxSettings {
        freq_mhz: Some((mhz * 1e9) as i64),
        mode: Some(mode as i32),
        profile: Some(profile as i32),
        drive_db: Some(env("DRIVE", "-20").parse().unwrap()),
        drive4: Some(env("DRIVE4", "15").parse().unwrap()),
        pa: Some(env("PA", "1") == "1"),
        loopback: Some(loopback),
        // (the receiver on the TX frequency records what goes out: not muted while keyed)
        rx_mute: Some(env("RXMUTE", "0") == "1"),
        test: std::env::var("TEST").ok().map(|t| {
            let f: Vec<f32> = t.split(',').map(|x| x.parse().unwrap()).collect();
            pb::TestSignal {
                on: true,
                f1_hz: f[0],
                f2_hz: f.get(1).copied().unwrap_or(0.0),
                level_dbfs: env("LEVEL", "0").parse().unwrap(),
                processed: env("PROCESSED", "0") == "1",
            }
        }),
        ..Default::default()
    };
    tx.send(frame(2, C::TxSettings(settings))).await.unwrap();
    // REHEARSE=1: the chain runs without keying (no PTT); MONITOR=1 (or rehearsing): the processed audio comes back.
    let rehearse = env("REHEARSE", "0") == "1";
    let monitor = rehearse || env("MONITOR", "0") == "1";
    if monitor {
        tx.send(frame(5, C::TxMonitor(pb::TxMonitor { audio: true, rehearse, as_sent: false }))).await.unwrap();
    }
    // PS=1: measure; PS=correct: and correct (printing the correction as it learns).
    let ps_mode = env("PS", "0");
    if ps_mode != "0" {
        tx.send(frame(
            7,
            C::PsControl(pb::PsControl {
                monitor: true,
                correct: ps_mode == "correct",
                reset: false,
                auto_feedback: false,
            }),
        ))
        .await
        .unwrap();
    }
    let mut ps_seen = (0i32, 0u32, String::new());
    let mut ps_last: Option<pb::PsState> = None;
    let mut mon: Vec<i16> = Vec::new();
    let mut mon_dec = opus::Decoder::new(48_000, opus::Channels::Mono).unwrap();
    let mut mon_buf = vec![0i16; 5_760];
    tokio::time::sleep(Duration::from_millis(300)).await;
    let start = Instant::now();
    if rehearse {
        println!("rehearsing (no PTT; {source})");
    } else if let Some(t) = &cw_text {
        println!("CW ({}; {t:?} at {} wpm)", if loopback { "loopback, no RF" } else { "RF" }, env("WPM", "20"));
        tx.send(frame(
            3,
            C::CwText(pb::CwText { text: t.clone(), stop: false, wpm: env("WPM", "20").parse().unwrap() }),
        ))
        .await
        .unwrap();
    } else {
        println!("PTT on ({}; {})", if loopback { "loopback, no RF" } else { "RF" }, source);
        tx.send(frame(3, C::Ptt(pb::Ptt { on: true, tune, auto: false }))).await.unwrap();
    }
    let mut next_frame = start;
    let mut next_renew = start;
    let mut next_show = start;
    let mut pos = 0usize;
    let mut seq = 0u16;
    let mut last_status: Option<pb::TxStatus> = None;
    let mut ptt_off_at: Option<Instant> = None;
    let finish = start + Duration::from_secs_f32(secs + 1.5);
    loop {
        let now = Instant::now();
        if now >= finish {
            break;
        }
        let renewing = stop_renew.is_none_or(|s| now.duration_since(start).as_secs_f32() < s);
        if ptt_off_at.is_none() && now >= next_renew && renewing {
            tx.send(frame(0, C::TxRenew(pb::TxRenew {}))).await.unwrap();
            next_renew += Duration::from_millis(100);
        }
        if ptt_off_at.is_none() && now >= next_frame && !tune && std::env::var("TEST").is_err() {
            let end = (pos + 960).min(audio.len());
            if pos < end {
                let mut m = Vec::with_capacity(16 + 1_920);
                wire::meters::audio::header(&mut m, 0, seq, 0, 0, 0, 48_000, 1);
                m[0] = 0x21;
                for v in &audio[pos..end] {
                    m.extend_from_slice(&((v * 32_767.0).clamp(-32_767.0, 32_767.0) as i16).to_le_bytes());
                }
                tx.send(Message::Binary(m.into())).await.unwrap();
                seq = seq.wrapping_add(1);
                pos = end;
            }
            next_frame += Duration::from_millis(20);
        }
        if ptt_off_at.is_none() && cw_text.is_some() && now.duration_since(start).as_secs_f32() >= secs {
            println!("CW stop");
            tx.send(frame(4, C::CwText(pb::CwText { text: String::new(), stop: true, wpm: 0.0 }))).await.unwrap();
            ptt_off_at = Some(now);
        }
        if ptt_off_at.is_none() && now.duration_since(start).as_secs_f32() >= secs {
            println!("{}", if rehearse { "rehearsal off" } else { "PTT off" });
            if rehearse {
                tx.send(frame(6, C::TxMonitor(pb::TxMonitor { audio: true, rehearse: false, as_sent: false })))
                    .await
                    .unwrap();
            }
            tx.send(frame(4, C::Ptt(pb::Ptt { on: false, tune: false, auto: false }))).await.unwrap();
            ptt_off_at = Some(now);
        }
        if now >= next_show {
            if let Some(t) = &last_status {
                show(t, now.duration_since(start).as_secs_f32());
            }
            next_show += Duration::from_millis(500);
        }
        tokio::select! {
            m = tx.next() => {
                if let Some(Ok(Message::Binary(b))) = &m && b[0] == 0x22 {
                    let h = b[1] as usize;
                    if b[6] == 1 {
                        if let Ok(n) = mon_dec.decode(&b[h..], &mut mon_buf, false) { mon.extend_from_slice(&mon_buf[..n]); }
                    } else {
                        mon.extend(b[h..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])));
                    }
                }
                if let Some(Ok(Message::Binary(b))) = m && b[0] == 1 {
                    match pb::ServerMessage::decode(&b[2..]).unwrap().msg {
                        Some(S::TxStatus(t)) => last_status = Some(t),
                        Some(S::PsState(p)) => {
                            let k = (p.correction, p.updates, p.note.clone());
                            if p.correction != 0 && k != ps_seen {
                                let worst = p.correction_db.iter().cloned().fold(0f32, |a, v| if v.abs() > a.abs() { v } else { a });
                                println!(
                                    "  PS correction {} · {} updates · residual {:.1} dB · peak {:.2} · max gain {:+.2} dB · level {:+.2} dB · IMD3 {} · {}",
                                    p.correction, p.updates, p.residual_db, p.peak, worst, p.level_adjust_db,
                                    p.imd3_dbc.map_or("-".into(), |v| format!("{v:.1}")), p.note
                                );
                                ps_seen = k;
                            }
                            if p.blocks > 0 { ps_last = Some(p); }
                        }
                        Some(S::Error(e)) => println!("tx error: {}", e.message),
                        _ => {}
                    }
                }
            }
            m = rx.next() => {
                if let Some(Ok(Message::Binary(b))) = m && b[0] == 0x20 {
                    let h = b[1] as usize;
                    got.extend(b[h..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])));
                }
            }
            m = async { match rx2.as_mut() { Some(w) => w.next().await, None => std::future::pending().await } } => {
                if let Some(Ok(Message::Binary(b))) = &m && b[0] == 1
                    && let Ok(pb::ServerMessage { msg: Some(S::RadioStatus(r)), .. }) = pb::ServerMessage::decode(&b[2..])
                {
                    println!("   listener radio: LNA {:.0} dB, ADC peak {:.1} dBFS, clips {}/s, clock {}", r.lna_db, r.adc_peak_dbfs, r.adc_clips, r.clock);
                }
                if let Some(Ok(Message::Binary(b))) = m && b[0] == 0x20 {
                    let h = b[1] as usize;
                    got2.extend(b[h..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])));
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(2)) => {}
        }
    }
    if let Some(t) = &last_status {
        show(t, Instant::now().duration_since(start).as_secs_f32());
    }
    let peak = got.iter().map(|v| v.unsigned_abs()).max().unwrap_or(0);
    println!(
        "received {:.2} s of audio, peak {:.1} dBFS",
        got.len() as f32 / 48_000.0,
        20.0 * (peak.max(1) as f32 / 32_768.0).log10()
    );
    if let Some(p) = &ps_last {
        println!(
            "PureSignal tap: {} blocks, feedback {:.1} dBFS, IMD3 {} IMD5 {} IMD7 {} dBc, balance {} dB {}",
            p.blocks,
            p.feedback_dbfs,
            p.imd3_dbc.map_or("-".into(), |v| format!("{v:.1}")),
            p.imd5_dbc.map_or("-".into(), |v| format!("{v:.1}")),
            p.imd7_dbc.map_or("-".into(), |v| format!("{v:.1}")),
            p.tone_balance_db.map_or("-".into(), |v| format!("{v:.2}")),
            p.note
        );
        if let Ok(f) = std::env::var("PSOUT") {
            let t: String = p.spectrum_db.iter().map(|v| format!("{v:.2}\n")).collect();
            std::fs::write(&f, t).unwrap();
        }
    } else if env("PS", "0") == "1" {
        println!("PureSignal tap: nothing measured");
    }
    if monitor {
        let peak = mon.iter().map(|v| v.unsigned_abs()).max().unwrap_or(0);
        println!(
            "monitor: {:.2} s of audio, peak {:.1} dBFS",
            mon.len() as f32 / 48_000.0,
            20.0 * (peak.max(1) as f32 / 32_768.0).log10()
        );
        if let Ok(p) = std::env::var("MON") {
            wav_write(&p, &mon, 1);
            println!("saved {p}");
        }
    }
    if let Ok(p) = std::env::var("OUT") {
        wav_write(&p, &got, channels);
        println!("saved {p}");
    }
    if rx2.is_some() {
        let peak = got2.iter().map(|v| v.unsigned_abs()).max().unwrap_or(0);
        println!(
            "listener: {:.2} s of audio, peak {:.1} dBFS",
            got2.len() as f32 / 48_000.0,
            20.0 * (peak.max(1) as f32 / 32_768.0).log10()
        );
        if let Ok(p) = std::env::var("OUT2") {
            wav_write(&p, &got2, 1);
            println!("saved {p}");
        }
    }
}
