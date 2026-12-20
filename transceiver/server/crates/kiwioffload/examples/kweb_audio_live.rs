//! kweb demodulating for us, from a real KiwiSDR (Offload), as its page gets it with the audio on:
//! `cargo run -p kiwioffload --example kweb_audio_live -- <host> [web port] [seconds] [wav path] [codec]`.
//!
//! Joins kweb as a listener with audio (`/ws`: kweb makes its VFO), tunes 7.074 MHz USB (unless that would move the
//! shared free window: then it listens where kweb put it), sets a waterfall view of 7.074 MHz +-25 kHz on the same
//! connection, and for the seconds given (10) reports the frames (codec, rate, channels, their stamps against this
//! computer's clock, seq gaps), the audio's level each second, the meter, the rows, and kweb's notes; the audio goes
//! to a WAV file. It sends only the page's tune, vfo (USB and the codec asked for, if any), view and visibility
//! messages for its own VFO: no source, ddc, owner or admin message; it leaves with a WebSocket close.

use kiwioffload::{KwebAudio, KwebAudioEvent, KwebAudioOptions, KwebCodec, KwebMode};
use std::io::Write;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(host) = args.next() else {
        eprintln!("usage: kweb_audio_live <host> [web port] [seconds] [wav path] [codec]");
        return;
    };
    let port = args.next().and_then(|p| p.parse().ok()).unwrap_or(kiwioffload::WEB_PORT);
    let secs: f64 = args.next().and_then(|p| p.parse().ok()).unwrap_or(10.0);
    let wav = args.next().unwrap_or_else(|| "kweb_audio_live.wav".into());
    let codec = args.next().and_then(|c| KwebCodec::parse(&c));
    let t_join = Instant::now();
    let a = match KwebAudio::connect(&host, port, KwebAudioOptions::default()) {
        Ok(a) => a,
        Err(e) => {
            println!("connect: {e}");
            return;
        }
    };
    println!("joined in {:.0} ms", t_join.elapsed().as_secs_f64() * 1e3);
    let s = a.status().unwrap();
    println!(
        "band 0-{:.4} MHz; {} users, owner {}; on {} ({:.1} kHz +-{:.0} kHz, {}), DDC {}{}; CPU free {:?} %; GPS {}",
        s.base.top_hz / 1e6,
        s.base.users,
        s.base.owner,
        s.source_name,
        s.source_fc_hz / 1e3,
        s.source_fs_hz * 0.4 / 1e3,
        s.source_state,
        s.base.ddc_state,
        if s.base.msg.is_empty() { String::new() } else { format!(": {}", s.base.msg) },
        s.base.cpu_free,
        s.gps.as_ref().map_or("none".to_string(), |g| format!("{} (ADC {:+.3} ppm)", g.fix, g.ppm)),
    );
    for x in &s.sources {
        println!(
            "  source {:>5} {:<24} {:>10.1} kHz +-{:>4.0} kHz  {:>2} users  {}",
            x.key,
            x.name,
            x.fc_hz / 1e3,
            x.fs_hz * 0.4 / 1e3,
            x.users,
            x.state
        );
    }
    match s.vfo() {
        Some(v) => println!(
            "VFO {}: {:.2} kHz {} {}..{} Hz, codec {}, AGC {}, squelch {}",
            v.id,
            v.f_hz / 1e3,
            v.mode.name(),
            v.lo_hz,
            v.hi_hz,
            v.codec.name(),
            v.agc.name(),
            v.squelch.kind.name()
        ),
        None => println!("no VFO yet (kweb's notes say why)"),
    }
    let rx = a.events();
    match a.tune(7.074e6) {
        Ok(()) => println!("tune 7074.000 kHz"),
        Err(e) => println!("tune 7074.000 kHz: not sent: {e}"),
    }
    let mut v = a.vfo_settings().unwrap_or_default();
    v.mode = KwebMode::Usb;
    (v.lo_hz, v.hi_hz) = KwebMode::Usb.default_passband();
    if let Some(c) = codec {
        v.codec = c;
    }
    if let Err(e) = a.set_vfo(&v) {
        println!("vfo: {e}");
    }
    if let Err(e) = a.set_view(7.074e6, 50e3, 1024) {
        println!("view: {e}");
    }
    let t0 = Instant::now();
    let (mut frames, mut missed, mut rows, mut muted) = (0u64, 0u64, 0u64, 0u64);
    let mut pcm: Vec<f32> = Vec::new();
    let (mut rate, mut chans) = (0u32, 1u8);
    let mut sec_sum = 0f64;
    let mut sec_n = 0usize;
    let mut sec_peak = 0f32;
    let mut t_sec = Instant::now();
    let mut lat: Vec<f64> = Vec::new();
    let mut gaps_in_time = 0u32;
    let mut last_end: Option<f64> = None;
    let mut codecs = std::collections::BTreeMap::new();
    let mut stamps = std::collections::BTreeMap::new();
    let mut first_rx: Option<Instant> = None;
    while t0.elapsed().as_secs_f64() < secs {
        let Ok(e) = rx.recv_timeout(Duration::from_millis(100)) else { continue };
        match e {
            KwebAudioEvent::Audio(f) => {
                first_rx.get_or_insert(f.received);
                frames += 1;
                missed += f.missed as u64;
                muted += f.muted as u64;
                *codecs.entry(f.codec.name()).or_insert(0u32) += 1;
                *stamps.entry(format!("{:?}", f.stamp)).or_insert(0u32) += 1;
                if rate != f.rate || chans != f.channels {
                    if rate != 0 {
                        println!(
                            "  the stream is now {} Hz x{} (was {} Hz x{}): the WAV starts again",
                            f.rate, f.channels, rate, chans
                        );
                    }
                    (rate, chans) = (f.rate, f.channels);
                    pcm.clear();
                }
                let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs_f64();
                let end = f.first_sample_utc() + f.frames() as f64 / f.rate as f64;
                lat.push(now - end);
                if let Some(le) = last_end
                    && (f.first_sample_utc() - le).abs() > 1e-4
                {
                    gaps_in_time += 1;
                    if gaps_in_time <= 5 {
                        println!(
                            "  frame seq {} ({} {:?}) starts {:+.3} ms from where the last ended",
                            f.seq,
                            f.codec.name(),
                            f.stamp,
                            (f.first_sample_utc() - le) * 1e3
                        );
                    }
                }
                last_end = Some(end);
                pcm.extend(&f.samples);
                for &x in &f.samples {
                    sec_sum += (x as f64) * (x as f64);
                    sec_peak = sec_peak.max(x.abs());
                }
                sec_n += f.samples.len();
            }
            KwebAudioEvent::Meter(m) => {
                if t_sec.elapsed() >= Duration::from_secs(1) {
                    let rms = if sec_n > 0 { 10.0 * (sec_sum / sec_n as f64).log10() } else { f64::NAN };
                    println!(
                        "  {:4.1} s: audio {:6.1} dBFS rms, peak {:6.1} dBFS | meter level {:6.1} dBFS, SNR {:5.1} dB, N0 {:6.1} dBFS/bin, squelch {} {}",
                        t0.elapsed().as_secs_f64(),
                        rms,
                        20.0 * (sec_peak.max(1e-9) as f64).log10(),
                        m.level_dbfs,
                        m.snr_db,
                        m.n0_dbfs,
                        m.squelch.name(),
                        if m.open { "open" } else { "closed" }
                    );
                    (sec_sum, sec_n, sec_peak) = (0.0, 0, 0.0);
                    t_sec = Instant::now();
                }
            }
            KwebAudioEvent::Row(_) => rows += 1,
            KwebAudioEvent::Zoom(z) => println!(
                "  zoom: {:?} ({:.1} Hz bins){}",
                z.tier,
                z.detail_hz,
                z.why.map(|w| format!(": {w}")).unwrap_or_default()
            ),
            KwebAudioEvent::Note(n) => println!("  note ({:?}): {}", n.kind, n.text),
            KwebAudioEvent::Status(_) => {}
            KwebAudioEvent::Closed(e) => {
                println!("  closed: {e}");
                break;
            }
        }
    }
    let el = t0.elapsed().as_secs_f64();
    let fr_span = first_rx.map_or(0.0, |t| t.elapsed().as_secs_f64());
    println!(
        "\n{frames} frames in {el:.1} s ({:.1}/s since the first), {missed} missed by seq, {gaps_in_time} not following on in time, {muted} muted; codecs {codecs:?}; stamps {stamps:?}",
        frames as f64 / fr_span.max(1e-9)
    );
    if !lat.is_empty() {
        let mut l = lat.clone();
        l.sort_by(|a, b| a.partial_cmp(b).unwrap());
        println!(
            "arrival here after the last sample's stamp: min {:.1} ms, median {:.1} ms, max {:.1} ms (this computer's clock against the box's)",
            l[0] * 1e3,
            l[l.len() / 2] * 1e3,
            l[l.len() - 1] * 1e3
        );
    }
    println!("rows {rows} ({:.1}/s); stats {:?}; audio {:?}", rows as f64 / el, a.stats(), a.audio_stats());
    if let Some(v) = a.vfo() {
        println!(
            "VFO now: {:.3} kHz {} {}..{} Hz, codec {}, in its source {}",
            v.f_hz / 1e3,
            v.mode.name(),
            v.lo_hz,
            v.hi_hz,
            v.codec.name(),
            v.in_window
        );
    }
    if let Some(s) = a.status() {
        println!("on {} ({:.1} kHz)", s.source_name, s.source_fc_hz / 1e3);
    }
    a.close();
    if rate > 0 {
        match write_wav(&wav, rate, chans, &pcm) {
            Ok(()) => {
                println!("wrote {wav}: {:.1} s at {rate} Hz x{chans}", pcm.len() as f64 / (rate as f64 * chans as f64))
            }
            Err(e) => println!("{wav}: {e}"),
        }
    }
}

fn write_wav(path: &str, rate: u32, ch: u8, x: &[f32]) -> std::io::Result<()> {
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    let n = (x.len() * 2) as u32;
    f.write_all(b"RIFF")?;
    f.write_all(&(36 + n).to_le_bytes())?;
    f.write_all(b"WAVEfmt ")?;
    f.write_all(&16u32.to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?;
    f.write_all(&(ch as u16).to_le_bytes())?;
    f.write_all(&rate.to_le_bytes())?;
    f.write_all(&(rate * ch as u32 * 2).to_le_bytes())?;
    f.write_all(&(ch as u16 * 2).to_le_bytes())?;
    f.write_all(&16u16.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&n.to_le_bytes())?;
    for &s in x {
        f.write_all(&((s * 32768.0).round().clamp(-32768.0, 32767.0) as i16).to_le_bytes())?;
    }
    Ok(())
}
