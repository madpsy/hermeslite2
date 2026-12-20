//! A short session against a real KiwiSDR (Offload): `cargo run -p kiwioffload --example live -- <host>`.
//!
//! Probes it; attaches over TCP (only if no host is attached) with one slice at 909 kHz (R 256, 12 bits) for 10 s,
//! then 910 kHz for 3 s (the carrier should move to -1 kHz: the sign of the spectrum); reports the rate against
//! adc_hz / 2R, losses, the carrier's level and offset, the time source and the samples' age; deletes the slice and
//! detaches. Then tries the data on UDP for a few seconds. It touches only the slice it creates, never the box's
//! settings, and detaches on every path (the host's Drop does too).

use kiwioffload::{Board, Complex32, Event, Host, Identity, IqBlock, Options, SliceSpec, TimeMap, Transport};
use rustfft::FftPlanner;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn main() {
    let Some(host) = std::env::args().nth(1) else {
        eprintln!("usage: live <host>");
        return;
    };
    let port = kiwioffload::DEFAULT_PORT;
    let info = match kiwioffload::probe(&host, port, Duration::from_secs(3)) {
        Ok(i) => i,
        Err(e) => {
            println!("probe: {e}");
            return;
        }
    };
    println!(
        "probe: kbridge {} fpga {} ({}), board {:?}, {} DDCs ({} narrow), adc {:.1} Hz, time {}, host attached {} {}",
        info.kbridge,
        info.fpga,
        info.fpga_build,
        info.hardware().kind,
        info.ddcs,
        info.narrow_ddcs,
        info.adc_hz,
        info.time_source,
        info.host_attached,
        info.holder().unwrap_or_default()
    );
    println!(
        "budget: SPI {:.1} lanes {:.1} total {:.1} Mbit/s, snapshots {:.2} Mbit/s on {}, standing slices {}",
        info.spi_max_bps / 1e6,
        info.lanes_max_bps / 1e6,
        info.total_max_bps / 1e6,
        info.snapshot_bps / 1e6,
        info.snapshot_link,
        info.standing_slices
    );
    match kiwioffload::identify(&host, kiwioffload::WEB_PORT, Duration::from_secs(3)) {
        Identity::KiwiOffload { kweb, .. } => println!("identify: KiwiSDR (Offload), kweb page {kweb}"),
        x => println!("identify: {x:?}"),
    }
    if info.host_attached {
        println!("another host is attached: not attaching");
        return;
    }
    session(&host, port, &info, Transport::Tcp, Duration::from_secs(10), true);
    session(&host, port, &info, Transport::Udp, Duration::from_secs(4), false);
}

fn session(host: &str, port: u16, info: &kiwioffload::Info, t: Transport, secs: Duration, retune: bool) {
    println!("\n== {t:?}");
    let opts = Options { transport: t, label: "hl2trx test".into(), ..Default::default() };
    let h = match Host::attach(host, port, opts) {
        Ok(h) => h,
        Err(e) => {
            println!("attach: {e}");
            return;
        }
    };
    println!("attached; standing slices {:?}", h.foreign_slices());
    let board: Board = info.hardware();
    let Some(id) = h.free_slice() else {
        println!("no slice id free");
        return;
    };
    let spec = SliceSpec { bits: 12, ..SliceSpec::new(909e3, board.width_for_r(256)) };
    if let Err(e) = h.set_slice(id, &spec) {
        println!("set: {e}");
        return;
    }
    let rx = h.events();
    let mut run = Run::default();
    let mut standing = Run::default();
    let t0 = Instant::now();
    let mut retuned = false;
    while t0.elapsed() < secs + if retune { Duration::from_secs(3) } else { Duration::ZERO } {
        if retune && !retuned && t0.elapsed() >= secs {
            run.report("909 kHz", info.adc_hz);
            standing.report("standing slice 0", info.adc_hz);
            run = Run { map: run.map, ..Run::default() };
            let _ = h.retune(id, 910e3);
            retuned = true;
        }
        let Ok(e) = rx.recv_timeout(Duration::from_millis(200)) else { continue };
        match e {
            Event::Slice(m) => println!(
                "  KOS1 slice {} ddc {:?} rel {} status {:?} R {} gain {} bits {} {:.3} kHz fs {:.3}: {}",
                m.slice,
                m.ddc,
                m.rel,
                m.status,
                m.r,
                m.gain,
                m.bits,
                m.freq_hz / 1e3,
                m.fs,
                m.msg
            ),
            Event::Time(tm) => {
                if run.map.is_none() {
                    println!(
                        "  KOT1 src {} adc {:.3} Hz age {:.2} s c0 {} c1 {}",
                        tm.src.name(),
                        tm.adc_hz,
                        tm.age_s,
                        tm.t_off_c0,
                        tm.t_off_c1
                    );
                }
                run.map = Some(tm);
            }
            Event::Iq(b) if b.slice == Some(id) => run.block(&b),
            Event::Iq(b) if b.slice == Some(0) && !retuned => standing.block(&b),
            Event::Gap(g) if g.slice == Some(id) => {
                run.gaps += 1;
                run.gap_samples += g.samples;
            }
            Event::Resync(r) => println!("  resync: {r:?}"),
            Event::Closed(e) => {
                println!("  closed: {e}");
                break;
            }
            _ => {}
        }
    }
    run.report(if retuned { "910 kHz" } else { "909 kHz" }, info.adc_hz);
    let st = h.stats();
    println!(
        "  decoder: bytes {} datagrams {} lost {} resyncs {} realigns {} bad groups {} dropped blocks {} unnamed {}",
        st.decoder.bytes,
        st.decoder.datagrams,
        st.decoder.lost,
        st.decoder.resyncs,
        st.decoder.realigns,
        st.decoder.bad_groups,
        st.dropped_blocks,
        st.unnamed_blocks
    );
    match h.detach() {
        Ok(()) => println!("  slice deleted, detached"),
        Err(e) => println!("  detach: {e}"),
    }
}

#[derive(Default)]
struct Run {
    first: Option<(Instant, u64)>,
    last: Option<(Instant, u64)>,
    samples: u64,
    gaps: u64,
    gap_samples: u64,
    r: u32,
    gain: u32,
    rtick: u64,
    keep: Vec<Complex32>,
    map: Option<TimeMap>,
    age_ms: Vec<f64>,
}

impl Run {
    fn block(&mut self, b: &IqBlock) {
        let now = Instant::now();
        let end = b.index + b.iq.len() as u64;
        if self.rtick != b.rtick {
            // a new configuration (the retune): counted from its marker
            (self.rtick, self.first, self.samples) = (b.rtick, None, 0);
            self.keep.clear();
        }
        if self.first.is_none() {
            self.first = Some((now, end));
        }
        self.last = Some((now, end));
        self.samples += b.iq.len() as u64;
        self.r = b.r;
        self.gain = b.gain;
        // the last 2^17 samples (1 s at R 256)
        self.keep.extend_from_slice(&b.iq);
        if self.keep.len() > 1 << 18 {
            self.keep.drain(..self.keep.len() - (1 << 17));
        }
        if let Some(m) = &self.map
            && let Some(ns) = m.sample_utc_ns(b.rtick, b.r, end - 1)
        {
            let now_ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos() as i64;
            self.age_ms.push((now_ns - ns) as f64 / 1e6);
        }
    }

    fn report(&self, what: &str, adc_hz: f64) {
        let (Some((t1, i1)), Some((t2, i2))) = (self.first, self.last) else {
            println!("  {what}: no samples");
            return;
        };
        let want = adc_hz / (2.0 * self.r.max(1) as f64);
        let dt = (t2 - t1).as_secs_f64();
        println!(
            "  {what}: {} samples, R {} gain {}; rate {:.1} S/s over {:.1} s (adc_hz/2R {:.3}); gaps {} ({} samples)",
            self.samples,
            self.r,
            self.gain,
            (i2 - i1) as f64 / dt.max(1e-9),
            dt,
            want,
            self.gaps,
            self.gap_samples
        );
        if !self.age_ms.is_empty() {
            let mut a = self.age_ms.clone();
            a.sort_by(f64::total_cmp);
            println!(
                "  sample age at arrival (UTC from KOT1 vs this clock): min {:.1} median {:.1} max {:.1} ms",
                a[0],
                a[a.len() / 2],
                a[a.len() - 1]
            );
        }
        let n = 1usize << 17;
        if self.keep.len() < n {
            return;
        }
        let x = &self.keep[self.keep.len() - n..];
        let mut buf: Vec<rustfft::num_complex::Complex<f32>> = x
            .iter()
            .enumerate()
            .map(|(k, z)| {
                let w = 0.5 - 0.5 * (2.0 * std::f32::consts::PI * k as f32 / n as f32).cos();
                rustfft::num_complex::Complex::new(z.re * w, z.im * w)
            })
            .collect();
        FftPlanner::new().plan_fft_forward(n).process(&mut buf);
        let p: Vec<f64> = buf.iter().map(|c| c.norm_sqr() as f64).collect();
        // the strongest few, 200 Hz apart
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|&a, &b| p[b].total_cmp(&p[a]));
        let mut peaks: Vec<usize> = Vec::new();
        for &i in &order {
            if peaks.iter().all(|&q| {
                (i as i64 - q as i64).rem_euclid(n as i64).min((q as i64 - i as i64).rem_euclid(n as i64)) > 200
            }) {
                peaks.push(i);
                if peaks.len() == 5 {
                    break;
                }
            }
        }
        let others: Vec<String> = peaks[1..]
            .iter()
            .map(|&i| {
                let f = if i > n / 2 { i as f64 - n as f64 } else { i as f64 } * want / n as f64;
                format!("{:+.0} Hz {:.1} dBFS", f, 20.0 * (p[i].sqrt() / (n as f64 / 2.0)).log10())
            })
            .collect();
        println!("  next strongest: {}", others.join(", "));
        let k = peaks[0];
        let (a, b, c) = (p[(k + n - 1) % n].sqrt(), p[k].sqrt(), p[(k + 1) % n].sqrt());
        let d = 0.5 * (a - c) / (a - 2.0 * b + c);
        let bin = if k > n / 2 { k as f64 - n as f64 } else { k as f64 } + d;
        let fs = want;
        // a complex tone of amplitude A: Hann peak A N / 2
        let amp = b / (n as f64 / 2.0);
        let rms: f64 = x.iter().map(|z| z.norm_sqr() as f64).sum::<f64>() / n as f64;
        println!(
            "  carrier: {:+.2} Hz from the centre, {:.1} dBFS (tone amplitude; the slice's total power {:.1} dBFS)",
            bin * fs / n as f64,
            20.0 * amp.log10(),
            10.0 * rms.log10()
        );
    }
}
