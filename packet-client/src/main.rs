//! hl2trx-packet: a packet TNC without a browser. It's a client of an hl2trx server as its page's Packet window is: it
//! has a receiver, decodes here what's on it, and is the modem behind the server's KISS port. The server's encoder
//! transmits, when a program asks and the channel is clear, and only if this was started with --transmit.

mod args;
mod audio;
mod client;
mod net;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// We were told to stop.
static STOP: AtomicBool = AtomicBool::new(false);

pub fn stopping() -> bool {
    STOP.load(Ordering::Relaxed)
}

/// Told to stop, it says goodbye to the server; waiting on one that doesn't answer, it goes after this long.
const LAST: Duration = Duration::from_secs(6);

/// A line for whoever reads: nobody any more (`| head`), and it's done.
pub fn out(line: &str) {
    use std::io::Write;
    if writeln!(std::io::stdout(), "{line}").is_err() {
        STOP.store(true, Ordering::Relaxed);
    }
}

fn asked() {
    // (asked twice: at once)
    if STOP.swap(true, Ordering::Relaxed) {
        std::process::exit(130);
    }
    std::thread::spawn(|| {
        std::thread::sleep(LAST);
        std::process::exit(0);
    });
}

fn main() {
    let a = args::Args::read();
    if a.list_modems {
        return args::list_modems();
    }
    // (nohup: the terminal's end is not ours. The handler below would undo that)
    #[cfg(unix)]
    let nohup = unsafe {
        let mut was: libc::sigaction = std::mem::zeroed();
        libc::sigaction(libc::SIGHUP, std::ptr::null(), &mut was) == 0 && was.sa_sigaction == libc::SIG_IGN
    };
    if let Err(e) = ctrlc::set_handler(asked) {
        eprintln!("signals: {e}");
    }
    #[cfg(unix)]
    if nohup {
        unsafe { libc::signal(libc::SIGHUP, libc::SIG_IGN) };
    }
    if let Err(e) = client::Client::new(a).and_then(|mut c| c.run()) {
        eprintln!("{e}");
        std::process::exit(2);
    }
}
