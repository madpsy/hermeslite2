//! A command-line /ws/rx client: Hello, one view, then decodes its lines and reports.
//! `cargo run --example rxclient -- [ws://127.0.0.1:8073/ws/rx] [center MHz] [span kHz] [seconds] [radio ids to try…]`

use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};
use wire::pb::{self, client_message::Msg as C, server_message::Msg as S};
use wire::{Message as _, spectrum::Decoder};

fn frame(req_id: u32, m: C) -> Message {
    let mut out = vec![wire::TYPE_CONTROL, 2];
    pb::ClientMessage { req_id, msg: Some(m) }.encode(&mut out).unwrap();
    Message::Binary(out.into())
}

#[tokio::main]
async fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let url = a.first().cloned().unwrap_or("ws://127.0.0.1:8073/ws/rx".into());
    let center = a.get(1).and_then(|s| s.parse::<f64>().ok()).map(|m| m * 1e6).unwrap_or(19.2e6);
    let span = a.get(2).and_then(|s| s.parse::<f64>().ok()).map(|k| k * 1e3).unwrap_or(38.4e6);
    let secs = a.get(3).and_then(|s| s.parse::<u64>().ok()).unwrap_or(5);
    // Radios to take, in order: the next is tried when one is refused.
    let mut take: std::collections::VecDeque<u32> = a.iter().skip(4).filter_map(|s| s.parse().ok()).collect();
    if take.is_empty() {
        take.push_back(1);
    }
    let mut req = url.into_client_request().unwrap();
    req.headers_mut().insert("Sec-WebSocket-Protocol", wire::SUBPROTOCOL_RX.parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(req).await.expect("connect");
    ws.send(frame(1, C::Hello(pb::Hello { client: "rxclient".into(), session: vec![0x5a; 16], ..Default::default() })))
        .await
        .unwrap();
    let mut dec = Decoder::default();
    let (mut lines, mut fulls, mut bytes, mut errs) = (0, 0, 0usize, 0);
    let (mut audio_msgs, mut audio_bytes, mut disc, mut meters, mut last_signal) = (0u32, 0usize, 0u32, 0u32, 0i16);
    let end = tokio::time::Instant::now() + std::time::Duration::from_secs(secs);
    let (mut pcm, mut pcm_t) = ((0f64, 0usize), std::time::Instant::now());
    // PCM_OUT=<file.wav>: the PCM audio kept (mono, at the stream's rate).
    let (mut kept, mut kept_rate) = (Vec::<i16>::new(), 0u32);
    loop {
        let m = tokio::select! {
            m = ws.next() => m,
            _ = tokio::time::sleep_until(end) => break,
        };
        let Some(Ok(Message::Binary(b))) = m else {
            println!("socket: {m:?}");
            break;
        };
        bytes += b.len();
        match b[0] {
            0x01 => {
                let m = pb::ServerMessage::decode(&b[2..]).unwrap();
                match m.msg {
                    Some(S::Welcome(w)) => {
                        println!("welcome: user {}", w.user);
                        let id = take.pop_front().unwrap();
                        println!("taking radio {id}");
                        ws.send(frame(3, C::RadioTake(pb::RadioTake { radio_id: id }))).await.unwrap();
                    }
                    Some(S::Error(e)) => {
                        println!("error: {}", e.message);
                        if let Some(id) = take.pop_front() {
                            println!("taking radio {id}");
                            ws.send(frame(3, C::RadioTake(pb::RadioTake { radio_id: id }))).await.unwrap();
                        }
                    }
                    Some(S::RadioList(l)) => {
                        for r in l.radios {
                            println!(
                                "  radio {} {} {:?} holder {:?}",
                                r.radio_id,
                                r.address,
                                pb::Availability::try_from(r.availability).unwrap_or_default(),
                                r.holder.map(|h| (h.user, h.you))
                            );
                        }
                    }
                    Some(S::RadioBound(b)) => {
                        println!("bound to radio {}", b.radio_id);
                        // LNA=<dB>: the radio's RF gain fixed (manual) for the run.
                        if let Some(g) = std::env::var("LNA").ok().and_then(|v| v.parse::<f32>().ok()) {
                            ws.send(frame(
                                5,
                                C::RxGainSet(pb::RxGainSet {
                                    mode: pb::GainMode::Manual as i32,
                                    gain_db: Some(g),
                                    radio_id: 0,
                                }),
                            ))
                            .await
                            .unwrap();
                        }
                        let params = pb::ViewParams {
                            center_hz: Some(center),
                            span_hz: Some(span),
                            width_px: Some(1600),
                            line_rate: Some(10),
                            ..Default::default()
                        };
                        ws.send(frame(2, C::ViewCreate(pb::ViewCreate { client_ref: 1, params: Some(params) })))
                            .await
                            .unwrap();
                        // RX=<MHz>[,mode][,opus|pcm24...]: a receiver too.
                        if let Ok(rx) = std::env::var("RX") {
                            let mut it = rx.split(',');
                            let mhz: f64 = it.next().unwrap().parse().unwrap();
                            let mode = match it.next().unwrap_or("usb") {
                                "lsb" => pb::Mode::Lsb,
                                "am" => pb::Mode::Am,
                                "sam" => pb::Mode::Sam,
                                "fm" => pb::Mode::Fm,
                                "cwu" => pb::Mode::Cwu,
                                "iq" => pb::Mode::Iq,
                                _ => pb::Mode::Usb,
                            };
                            let (codec, rate) = match it.next().unwrap_or("opus") {
                                "pcm12" => (pb::Codec::PcmS16le, 12_000),
                                "pcm24" => (pb::Codec::PcmS16le, 24_000),
                                "pcm48" => (pb::Codec::PcmS16le, 48_000),
                                _ => (pb::Codec::Opus, 48_000),
                            };
                            let nr =
                                (it.next() == Some("nr")).then_some(pb::Nr { enabled: true, strength: 1.0, model: 0 });
                            // CTCSS=<Hz>: FM's tone squelch.
                            let ctcss_hz = std::env::var("CTCSS").ok().and_then(|v| v.parse().ok());
                            // PB=<lo>,<hi> (Hz): the passband; GAIN=<dB>: AGC off at that gain.
                            let pb: Option<(i32, i32)> = std::env::var("PB").ok().and_then(|v| {
                                let (a, b) = v.split_once(',')?;
                                Some((a.parse().ok()?, b.parse().ok()?))
                            });
                            let agc = std::env::var("GAIN").ok().and_then(|v| v.parse::<f32>().ok()).map(|g| pb::Agc {
                                speed: pb::RxAgc::Off as i32,
                                gain_db: Some(g),
                                ..Default::default()
                            });
                            let params = pb::ReceiverParams {
                                freq_mhz: Some((mhz * 1e9) as i64),
                                mode: Some(mode as i32),
                                nr,
                                ctcss_hz,
                                low_hz: pb.map(|p| p.0),
                                high_hz: pb.map(|p| p.1),
                                agc,
                                ..Default::default()
                            };
                            let audio =
                                pb::AudioSubscribe { codec: codec as i32, sample_rate: rate, ..Default::default() };
                            ws.send(frame(
                                4,
                                C::ReceiverCreate(pb::ReceiverCreate {
                                    client_ref: 9,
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
                        }
                    }
                    Some(S::ViewState(v)) => println!(
                        "view {}: source {} windows {:?} first {:.0} Hz, {:.1} Hz/px, rbw {:.1} Hz",
                        v.view_id, v.source, v.windows, v.first_px_hz, v.hz_per_px, v.rbw_hz
                    ),
                    Some(S::RadioStatus(r)) if std::env::var("STATUS").is_ok() => {
                        println!(
                            "status: LNA {:.0} dB, ADC peak {:.1} dBFS, clips {}",
                            r.lna_db, r.adc_peak_dbfs, r.adc_clips
                        )
                    }
                    Some(S::RadioStatus(_))
                    | Some(S::DdcWindows(_))
                    | Some(S::RxGain(_))
                    | Some(S::ServerStatus(_))
                    | Some(S::SnapshotEnd(_))
                    | Some(S::Ack(_)) => {}
                    other => println!("{other:?}"),
                }
            }
            0x10 => {
                if dec.apply(&b).is_ok() {
                    lines += 1;
                    fulls += (b[6] & 1) as u32;
                } else {
                    errs += 1;
                }
            }
            0x20 => {
                // PCM: the level each second (dBFS RMS), to see a squelch open and close.
                if b.len() > 16 && b[15] & 0x10 == 0 {
                    kept_rate = match b[14] {
                        1 => 12_000,
                        2 => 24_000,
                        _ => 48_000,
                    };
                    for c in b[16..].chunks_exact(2) {
                        kept.push(i16::from_le_bytes([c[0], c[1]]));
                        let v = i16::from_le_bytes([c[0], c[1]]) as f64 / 32768.0;
                        pcm.0 += v * v;
                        pcm.1 += 1;
                    }
                    if pcm_t.elapsed().as_secs_f64()
                        >= std::env::var("PCM_S").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0)
                    {
                        println!("audio {:.1} dBFS", 10.0 * (pcm.0 / pcm.1.max(1) as f64).max(1e-12).log10());
                        pcm = (0.0, 0);
                        pcm_t = std::time::Instant::now();
                    }
                }
                audio_msgs += 1;
                audio_bytes += b.len();
                disc += (b[7] & 1) as u32;
            }
            0x30 => {
                meters += 1;
                if b.len() >= 20 {
                    last_signal = i16::from_le_bytes([b[16], b[17]]);
                }
            }
            t => println!("type 0x{t:02x}"),
        }
    }
    if let Ok(path) = std::env::var("PCM_OUT") {
        let mut w = Vec::with_capacity(44 + kept.len() * 2);
        let n = (kept.len() * 2) as u32;
        w.extend_from_slice(b"RIFF");
        w.extend_from_slice(&(36 + n).to_le_bytes());
        w.extend_from_slice(b"WAVEfmt ");
        w.extend_from_slice(&16u32.to_le_bytes());
        w.extend_from_slice(&1u16.to_le_bytes());
        w.extend_from_slice(&1u16.to_le_bytes());
        w.extend_from_slice(&kept_rate.to_le_bytes());
        w.extend_from_slice(&(kept_rate * 2).to_le_bytes());
        w.extend_from_slice(&2u16.to_le_bytes());
        w.extend_from_slice(&16u16.to_le_bytes());
        w.extend_from_slice(b"data");
        w.extend_from_slice(&n.to_le_bytes());
        for v in &kept {
            w.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(&path, w).unwrap();
        println!("kept {:.1} s at {kept_rate} Hz in {path}", kept.len() as f64 / kept_rate.max(1) as f64);
    }
    if audio_msgs > 0 {
        println!(
            "audio: {audio_msgs} messages ({:.1}/s), {:.1} kB/s, {disc} discontinuities; {meters} meter messages, signal {:.1} dB",
            audio_msgs as f64 / secs as f64,
            audio_bytes as f64 / secs as f64 / 1e3,
            last_signal as f64 / 100.0
        );
    }
    let s = dec.scale.unwrap_or(wire::spectrum::Scale { ref_cdb: 0, step_cdb: 1 });
    let db: Vec<f32> = dec.held.iter().map(|&c| s.db(c)).collect();
    let mut sorted = db.clone();
    sorted.sort_by(f32::total_cmp);
    let pct = |p: f64| sorted.get((sorted.len() as f64 * p) as usize).cloned().unwrap_or(f32::NAN);
    println!(
        "{lines} lines ({fulls} full), {errs} errors, {:.1} kB/s; last line: floor {:.1} dB, median {:.1}, peak {:.1}",
        bytes as f64 / secs as f64 / 1e3,
        pct(0.2),
        pct(0.5),
        pct(0.999)
    );
}
