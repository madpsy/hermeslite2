//! Emergency stop: the stream runs with the gateware's run watchdog off, so a server that dies without stopping it
//! would leave the radio streaming (~320 Mbit/s) until it is power-cycled or another program stops it. Every
//! running engine registers its stream socket here; `stop_all` (from a panic hook or a signal) sends each radio
//! the stop datagram, a few times over, without taking any lock that a panicking thread could hold.
//! (Transmit is covered separately: the gateware's TX watchdog drops the carrier within 500 ms of the last packet.)

use hl2::io::StreamSender;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

static RADIOS: Mutex<Vec<(u64, StreamSender)>> = Mutex::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(1);

pub(crate) fn register(s: StreamSender) -> u64 {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    RADIOS.lock().push((id, s));
    id
}

pub(crate) fn unregister(id: u64) {
    RADIOS.lock().retain(|(i, _)| *i != id);
}

/// Stop every registered radio's stream. Safe to call from a panic hook.
pub fn stop_all() {
    let Some(radios) = RADIOS.try_lock_for(std::time::Duration::from_millis(50)) else { return };
    for _ in 0..3 {
        for (_, s) in radios.iter() {
            let _ = s.run(false, false);
        }
    }
}
