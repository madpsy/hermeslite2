//! A recording through the receiver: `rx <modem number or id> [option=value…] file.s16` (mono, 16 bits, at the modem's
//! rate; "-": standard input). A line a frame: `F <samples in so far> <hex> [how]`; a line each time the channel is
//! taken or left: `D <samples in so far> <0|1>`.
//! Options: hz, pairs, pair_hz, emphasis (0–2, 3 all), recovery, memory, fx25, il2p, crc, keep, dcd.

use packet::rx::{Emphasis, Receiver, Settings};
use packet::{Fx25, Il2p, Modem};
use std::io::Read;

fn main() {
    let mut args = std::env::args().skip(1);
    let modem = args.next().expect("a modem");
    let modem = modem.parse().ok().and_then(Modem::from_number).or_else(|| Modem::by_id(&modem)).expect("a modem");
    let mut s = Settings::new(modem);
    let mut file = None;
    for a in args {
        let Some((k, v)) = a.split_once('=') else {
            file = Some(a);
            continue;
        };
        let n: u16 = v.parse().expect("a number");
        match k {
            "hz" => s.hz = n as f32,
            "pairs" => s.pairs = n as u8,
            "pair_hz" => s.pair_hz = n,
            "emphasis" => {
                s.emphasis = [Emphasis::None, Emphasis::Db6, Emphasis::Db12, Emphasis::All][n.min(3) as usize]
            }
            "recovery" => s.bit_recovery = n != 0,
            "memory" => s.memory = n,
            "fx25" => s.fx25 = [Fx25::Off, Fx25::Receive, Fx25::Both][n.min(2) as usize],
            "il2p" => s.il2p = [Il2p::Off, Il2p::Receive, Il2p::Both, Il2p::Only][n.min(3) as usize],
            "crc" => s.il2p_crc = n != 0,
            "keep" => s.il2p_keep = n != 0,
            "dcd" => s.dcd_threshold = n,
            _ => panic!("no option {k}"),
        }
    }
    let mut bytes = Vec::new();
    match file.as_deref() {
        None | Some("-") => std::io::stdin().read_to_end(&mut bytes).expect("standard input"),
        Some(f) => std::fs::File::open(f).and_then(|mut f| f.read_to_end(&mut bytes)).expect("the file"),
    };
    let x: Vec<f32> = bytes.as_chunks().0.iter().map(|&b| i16::from_le_bytes(b) as f32 / 32768.0).collect();
    let mut rx = Receiver::new(s);
    let mut busy = false;
    let block = 512 * modem.rate() as usize / 12_000;
    for (i, x) in x.chunks_exact(block).enumerate() {
        rx.feed(x);
        for h in rx.take() {
            let hex: String = h.data.iter().map(|b| format!("{b:02x}")).collect();
            println!("F {} {hex} [{}]", h.at, h.how);
        }
        if rx.busy() != busy {
            busy = !busy;
            println!("D {} {}", (i + 1) * block, busy as u8);
        }
    }
}
