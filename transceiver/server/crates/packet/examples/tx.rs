//! Frames into a recording: `tx <modem number or id> [hz= fx25= il2p= crc= delay= tail=] out.s16`, frames as hex without
//! FCS on standard input, one a line, a line "=" after each transmission's last. Prints `O <samples so far>` after each.

use packet::tx::{Settings, Transmitter};
use packet::{Fx25, Il2p, Modem};
use std::io::Write;

fn main() {
    let mut args = std::env::args().skip(1);
    let modem = args.next().expect("a modem");
    let modem = modem.parse().ok().and_then(Modem::from_number).or_else(|| Modem::by_id(&modem)).expect("a modem");
    let mut s = Settings::new(modem);
    let mut file = String::new();
    for a in args {
        let Some((k, v)) = a.split_once('=') else {
            file = a;
            continue;
        };
        let n: u16 = v.parse().expect("a number");
        match k {
            "hz" => s.hz = n as f32,
            "fx25" => s.fx25 = [Fx25::Off, Fx25::Receive, Fx25::Both][n.min(2) as usize],
            "il2p" => s.il2p = [Il2p::Off, Il2p::Receive, Il2p::Both, Il2p::Only][n.min(3) as usize],
            "crc" => s.il2p_crc = n != 0,
            "delay" => s.txdelay_ms = n,
            "tail" => s.txtail_ms = n,
            _ => panic!("no option {k}"),
        }
    }
    let mut out = std::io::BufWriter::new(std::fs::File::create(file).expect("the file"));
    let mut tx = Transmitter::new(s);
    let mut n = 0;
    for line in std::io::stdin().lines().map_while(Result::ok) {
        if line != "=" {
            let hex: Vec<u8> = line.bytes().map(|b| (b as char).to_digit(16).unwrap_or(0) as u8).collect();
            tx.push(&hex.as_chunks::<2>().0.iter().map(|b| b[0] << 4 | b[1]).collect::<Vec<_>>()).expect("a frame");
            continue;
        }
        let mut x = [0.0f32; 1024];
        loop {
            let k = tx.fill(&mut x);
            for x in &x[..k] {
                out.write_all(&((x * 32768.0) as i16).to_le_bytes()).expect("the file");
            }
            n += k;
            if k < x.len() {
                break;
            }
        }
        println!("O {n}");
    }
}
