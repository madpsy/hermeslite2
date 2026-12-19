//! Receive-only check of the stream: snapshots plus DDCs, every datagram validated, counters printed.
//! Writes no transmit register.
//!
//!   cargo run -p hl2 --release --example probe -- 192.168.9.70 [secs] [MHz ...]

use hl2::io::{Control, Packet, Stream};
use hl2::proto::{self, DdcCfg};
use hl2::stream::{Decoder, Epoch, Event, Sink, Snapshot};
use num_complex::Complex32;
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

#[derive(Default)]
struct Count {
    samples: [u64; 10],
    power: [f64; 10],
    snaps: u64,
    snap_rms: f64,
    first_snap_tick: Option<u64>,
    last_snap_tick: u64,
    peak: u16,
    clips: u64,
    last_clip: Option<u16>,
    events: Vec<Event>,
}

impl Sink for Count {
    fn iq(&mut self, ep: &Epoch, _first: u64, data: &[Complex32]) {
        let d = ep.ddc as usize;
        self.samples[d] += data.len() as u64;
        self.power[d] += data.iter().map(|x| x.norm_sqr() as f64).sum::<f64>();
    }
    fn snapshot(&mut self, s: Snapshot) {
        self.snaps += 1;
        self.first_snap_tick.get_or_insert(s.tick);
        self.last_snap_tick = s.tick;
        let p: f64 = s.samples.iter().map(|&v| (v as f64 / 2048.0).powi(2)).sum::<f64>() / s.samples.len() as f64;
        self.snap_rms += p;
    }
    fn adc_status(&mut self, _w: u32, peak: u16, clips: u16) {
        self.peak = self.peak.max(peak);
        if let Some(l) = self.last_clip {
            self.clips += clips.wrapping_sub(l) as u64;
        }
        self.last_clip = Some(clips);
    }
    fn event(&mut self, ev: Event) {
        if !matches!(ev, Event::Marker { .. }) && self.events.len() < 20 {
            self.events.push(ev);
        }
    }
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ip: Ipv4Addr = args.first().map(|s| s.parse().expect("radio IP")).unwrap_or(Ipv4Addr::new(192, 168, 9, 70));
    let secs: f64 = args.get(1).map(|s| s.parse().expect("seconds")).unwrap_or(5.0);
    let freqs: Vec<f64> = if args.len() > 2 {
        args[2..].iter().map(|s| s.parse::<f64>().expect("MHz") * 1e6).collect()
    } else {
        vec![7.1e6, 14.1e6]
    };

    let ctl = Control::new(ip)?;
    let r = ctl.probe(Duration::from_millis(500))?.expect("no discovery reply");
    println!(
        "radio {ip}: MAC {}, gateware {}.{}, {} receivers, transmit {}, {}",
        r.mac_string(),
        r.gateware_major,
        r.gateware_minor,
        r.receivers,
        if r.can_transmit() { "yes" } else { "no" },
        if r.running { "busy (streaming)" } else { "idle" }
    );
    assert!(!r.running, "the radio is streaming to something else");

    let cfg = DdcCfg { r2: 1, bits: 16, enable: true };
    for (n, &f) in freqs.iter().enumerate() {
        for (a, d) in cfg.commands(n as u8, f, 0.0) {
            ctl.write(a, d)?;
        }
    }
    let (a, d) = proto::snapshots(true, 750);
    ctl.write(a, d)?;

    let mut stream = Stream::new(ip)?;
    let tx = stream.sender()?;
    tx.run(true, false)?;
    let mut dec = Decoder::new();
    let mut c = Count::default();
    let (mut status, mut replies, mut other) = (0u64, 0u64, 0u64);
    let mut first: Option<Instant> = None;
    let t0 = Instant::now();
    let mut next_keepalive = t0;
    while t0.elapsed().as_secs_f64() < secs {
        if Instant::now() >= next_keepalive {
            // Keepalive from the stream socket: rewrite the snapshot register with its value.
            tx.command(a, d)?;
            next_keepalive += Duration::from_millis(100);
        }
        match stream.recv(Duration::from_millis(20))? {
            Some(Packet::Stream(p)) => {
                first.get_or_insert_with(Instant::now);
                dec.datagram(p, &mut c)
            }
            Some(Packet::Status(_)) => status += 1,
            Some(Packet::Reply) => replies += 1,
            Some(Packet::Other) => other += 1,
            None => {}
        }
    }
    let start = first.map(|f| f.duration_since(t0).as_secs_f64()).unwrap_or(0.0);
    let el = t0.elapsed().as_secs_f64() - start;
    println!("first datagram {:.0} ms after run", start * 1e3);
    tx.run(false, false)?;
    for n in 0..freqs.len() {
        ctl.write(0x30, (n as u32) << 28)?;
    }
    ctl.write(0x38, 0)?;

    let s = &dec.stats;
    println!(
        "{:.1} s: {} datagrams ({:.0}/s), {} lost, {} corrupt, {} groups missing, {} desyncs; {} HLS1, {} keepalive replies, {} other",
        el,
        s.datagrams,
        s.datagrams as f64 / el,
        s.lost,
        s.corrupt,
        s.groups_missing,
        s.desyncs,
        status,
        replies,
        other
    );
    println!("ADC: peak {:.1} dBFS, {} clipped samples", 20.0 * (c.peak.max(1) as f64 / 2047.0).log10(), c.clips);
    for (n, &f) in freqs.iter().enumerate() {
        let rate = c.samples[n] as f64 / el;
        let p = c.power[n] / c.samples[n].max(1) as f64;
        println!(
            "DDC {n} {:9.4} MHz: {:.1} kS/s (expect 768.0), rms {:.1} dBFS",
            f / 1e6,
            rate / 1e3,
            10.0 * p.max(1e-20).log10()
        );
    }
    let span = (c.last_snap_tick.wrapping_sub(c.first_snap_tick.unwrap_or(0))) as f64 / proto::ADC_HZ;
    println!(
        "snapshots: {} complete ({:.1}/s by ADC ticks), {} incomplete, rms {:.1} dBFS",
        c.snaps,
        if span > 0.0 { (c.snaps - 1) as f64 / span } else { 0.0 },
        s.snapshots_incomplete,
        10.0 * (c.snap_rms / c.snaps.max(1) as f64).max(1e-20).log10()
    );
    if !c.events.is_empty() {
        println!("events: {:?}", c.events);
    }
    Ok(())
}
