//! The live receiver's events for a raw f32 recording: livelog file.f32 rate chunk
use sstv::live::{Event, Live};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let b = std::fs::read(&a[1]).unwrap();
    let x: Vec<f32> = b.chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
    let (fs, chunk): (f64, usize) = (a[2].parse().unwrap(), a[3].parse().unwrap());
    let mut l = Live::new(fs);
    for c in x.chunks(chunk) {
        l.push(c);
        for e in l.take_events() {
            match e {
                Event::Message(m) => println!("msg {m}"),
                Event::Picture(p) => {
                    println!("pic {} {} {}", p.mode.id, p.image.px.iter().map(|&v| v as u64).sum::<u64>(), p.meta)
                }
                Event::Call { call, picture } => println!("call {call} {picture:?}"),
            }
        }
    }
}
