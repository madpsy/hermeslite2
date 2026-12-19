//! The live receiver over modes, rates, chunk sizes and noise: how often it keeps the one picture sent, whole and in
//! its mode, with the original's header timing (wait 0) and with the wait.
use sstv::live::{Event, Live};
use sstv::modes;
use sstv::tx::{self, TxOpts};

fn picture(w: usize, h: usize) -> sstv::Image {
    let mut im = sstv::Image::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 3;
            im.px[i] = (128.0 + 100.0 * (x as f64 / w as f64 * 6.0).sin()) as u8;
            im.px[i + 1] = (128.0 + 100.0 * (y as f64 / h as f64 * 5.0).cos()) as u8;
            im.px[i + 2] = ((x + y) * 255 / (w + h)) as u8;
        }
    }
    im
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let snr: f64 = args.get(1).map_or(20.0, |s| s.parse().unwrap());
    let mut jobs = Vec::new();
    let ids: Vec<String> = args.get(2).map_or(
        vec!["m4", "s4", "r36", "pd50", "bw12", "sc60", "mp73n", "mc110n"].into_iter().map(String::from).collect(),
        |s| s.split(',').map(String::from).collect(),
    );
    let rates: Vec<f64> =
        args.get(3).map_or(vec![11025.0, 12000.0, 48000.0], |s| s.split(',').map(|r| r.parse().unwrap()).collect());
    for id in ids.iter().map(|s| s.as_str()) {
        for &fs in &rates {
            for chunk_ms in [10.0, 20.0, 80.0, 100.0] {
                for lead in [0.7, 1.0, 1.33] {
                    jobs.push((id, fs, chunk_ms, lead));
                }
            }
        }
    }
    let q = std::sync::Mutex::new(jobs);
    let res = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().unwrap().get() {
            s.spawn(|| {
                loop {
                    let Some((id, fs, chunk_ms, lead)) = q.lock().unwrap().pop() else { break };
                    let m = modes::by_id(id).unwrap();
                    let mut x = vec![0f32; (fs * lead) as usize];
                    x.extend(tx::encode(m, &picture(m.width, m.height), &TxOpts { fs, ..TxOpts::default() }));
                    x.extend(vec![0f32; (fs * 2.0) as usize]);
                    tx::add_noise(&mut x, 0.5, snr, fs, (lead * 100.0) as u32);
                    let chunk = (fs * chunk_ms / 1000.0) as usize;
                    let mut ok = [false; 2];
                    for (k, wait) in [0.0, sstv::live::VIS_WAIT_S].into_iter().enumerate() {
                        let mut l = Live::new(fs);
                        l.set_vis_wait(wait);
                        let mut pics = Vec::new();
                        let mut msgs = Vec::new();
                        for c in x.chunks(chunk) {
                            l.push(c);
                            for e in l.take_events() {
                                match e {
                                    Event::Picture(p) => pics.push(p),
                                    Event::Message(m) => msgs.push(m),
                                    _ => {}
                                }
                            }
                        }
                        if std::env::var("SWEEP_V").is_ok() && k == 1 {
                            println!(
                                "{id} {fs} {chunk_ms} {lead}: {} | {}",
                                msgs.join(" / "),
                                pics.iter()
                                    .map(|p| format!(
                                        "{} {}{} lines {} syncs {} snr {:.1}",
                                        p.mode.id,
                                        if p.partial { "part " } else { "" },
                                        p.status.vis,
                                        p.status.lines,
                                        p.status.syncs,
                                        p.status.snr
                                    ))
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            );
                        }
                        ok[k] = pics.len() == 1
                            && std::ptr::eq(pics[0].mode, m)
                            && !pics[0].partial
                            && pics[0].status.lines == m.nlines()
                            && pics[0].status.syncs * 5 >= m.nlines() * 4;
                    }
                    res.lock().unwrap().push((id, fs, chunk_ms, lead, ok));
                }
            });
        }
    });
    let res = res.into_inner().unwrap();
    for (id, fs, c, lead, ok) in &res {
        if !ok[0] || !ok[1] {
            println!("{id} {fs} {c} ms lead {lead}: original {} wait {}", ok[0], ok[1]);
        }
    }
    let n = res.len();
    println!(
        "snr {snr}: {n} runs; original kept {}, with the wait {}",
        res.iter().filter(|r| r.4[0]).count(),
        res.iter().filter(|r| r.4[1]).count()
    );
}
