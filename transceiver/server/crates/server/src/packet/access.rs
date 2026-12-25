//! When a modem may send: carrier sense with a slot time and persistence, step for step as the original's.
//!
//! Its time goes in blocks of 512 samples at 12 kHz (42.7 ms), the original's receive block, whichever the modem:
//! at the end of each, the time since the channel was last in use (or the last chance to send) goes up by one block.
//!
//! 1. A block in which the channel was in use starts it again from nothing.
//! 2. Once the slot time has gone by, the persistence is drawn: a wait of 0 to ½·(256 / persist)² more slot times,
//!    every length as likely. (Persist 255: up to half a slot; 128: up to two; 64: up to eight; 32: up to 32.)
//! 3. Once that has gone by too the channel is this modem's for this block: whatever waits is sent. If nothing does,
//!    it starts again from nothing: a frame that comes later waits what's left of the round it falls in, as if it had
//!    been there from its start.
//!
//! So on a channel long clear, a frame waits between two blocks and a slot time and its persistence, and two stations
//! with frames ready at the end of a third's transmission draw different waits. While this radio transmits (packet or
//! anything else) nothing is counted, and the round starts afresh after it: another station's reply comes first. (The
//! original does so after its own modem's transmission; after another modem's of its own it went on from where it was,
//! so could cut off the reply that one was waiting for.)
//!
//! The channel's state is the page's (`PacketBusy`), whose receiver hears the air some 100 to 200 ms late (the radio's
//! buffers, the network, the decoder's block): two stations that start within that of each other collide, as they would
//! on a TNC with a slow carrier detect. A longer slot time is the remedy on a busy channel.

use std::time::{Duration, Instant};

/// The original's receive block.
pub const BLOCK: Duration = Duration::from_nanos(512 * 1_000_000_000 / 12_000);
/// Heard nothing of the channel for this long: taken as in use (nothing is sent blind).
pub const STALE: Duration = Duration::from_secs(3);
/// The least persistence: the original's setup puts anything lower up to it (32 waits 16 slots on average already).
pub const MIN_PERSIST: u32 = 32;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Wait {
    Slot,
    /// ...and this much more, ms.
    Persist(f64),
}

#[derive(Debug)]
pub struct Access {
    slot_ms: f64,
    persist: u32,
    wait: Wait,
    /// Since the channel was last in use, or the last round ended, ms.
    clear_ms: f64,
    /// The end of the last block counted.
    at: Option<Instant>,
    /// The channel was in use at some point in the block being counted.
    used: bool,
}

/// The wait persistence adds, ms, for `draw` in 0–1.
pub fn persist_ms(slot_ms: f64, persist: u32, draw: f64) -> f64 {
    let x = 256.0 / persist.clamp(MIN_PERSIST, 255) as f64;
    (x * x).round() * draw * 0.5 * slot_ms
}

impl Access {
    pub fn new(slot_ms: u32, persist: u32) -> Access {
        let mut a = Access { slot_ms: 0.0, persist: 255, wait: Wait::Slot, clear_ms: 0.0, at: None, used: false };
        a.set(slot_ms, persist);
        a
    }

    /// New settings, from the next round.
    pub fn set(&mut self, slot_ms: u32, persist: u32) {
        self.slot_ms = slot_ms.min(60_000) as f64;
        self.persist = persist.clamp(MIN_PERSIST, 255);
    }

    /// The channel was in use, if only for a moment.
    pub fn in_use(&mut self) {
        self.used = true;
    }

    /// Nothing counted: this radio transmits.
    pub fn hold(&mut self) {
        (self.wait, self.clear_ms, self.at, self.used) = (Wait::Slot, 0.0, None, false);
    }

    /// Time has come to `now`, the channel in use or not: whether the modem may send. `draw` gives 0–1, any value as
    /// likely.
    pub fn step(&mut self, now: Instant, in_use: bool, draw: &mut dyn FnMut() -> f64) -> bool {
        self.used |= in_use;
        let Some(mut at) = self.at else {
            self.at = Some(now);
            return false;
        };
        let mut may = false;
        while now >= at + BLOCK {
            at += BLOCK;
            // (one chance, now: those of blocks gone by unseen, the server held up, aren't chances any more)
            may = self.block(draw);
        }
        self.at = Some(at);
        may
    }

    fn block(&mut self, draw: &mut dyn FnMut() -> f64) -> bool {
        self.clear_ms += BLOCK.as_secs_f64() * 1e3;
        if std::mem::take(&mut self.used) {
            (self.wait, self.clear_ms) = (Wait::Slot, 0.0);
        }
        match self.wait {
            Wait::Slot => {
                if self.clear_ms >= self.slot_ms {
                    self.wait = Wait::Persist(persist_ms(self.slot_ms, self.persist, draw()));
                }
                false
            }
            Wait::Persist(more) => {
                if self.clear_ms < self.slot_ms + more {
                    return false;
                }
                (self.wait, self.clear_ms) = (Wait::Slot, 0.0);
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `a` in 10 ms steps from `from` ms for `ms`, the channel in use where `busy` says: when it might send (ms).
    fn run(a: &mut Access, t0: Instant, from: u64, ms: u64, busy: impl Fn(u64) -> bool, draw: f64) -> Vec<u64> {
        (from / 10..(from + ms) / 10)
            .map(|k| k * 10)
            .filter(|&t| a.step(t0 + Duration::from_millis(t), busy(t), &mut || draw))
            .collect()
    }

    #[test]
    fn the_persistence_waits_as_the_originals() {
        // (roundf((256 / p)²) · random · 0.5 · slot)
        assert_eq!(persist_ms(100.0, 128, 1.0), 200.0);
        assert_eq!(persist_ms(100.0, 128, 0.25), 50.0);
        assert_eq!(persist_ms(100.0, 255, 1.0), 50.0);
        assert_eq!(persist_ms(100.0, 64, 1.0), 800.0);
        assert_eq!(persist_ms(100.0, 100, 1.0), 350.0); // (6.55 to 7)
        assert_eq!(persist_ms(100.0, 32, 1.0), 3_200.0);
        // (no division by nothing, and none of the waits of hours the original would have at 1)
        assert_eq!(persist_ms(100.0, 0, 1.0), 3_200.0);
        assert_eq!(persist_ms(100.0, 1, 1.0), 3_200.0);
        assert_eq!(persist_ms(0.0, 128, 1.0), 0.0);
    }

    #[test]
    fn a_clear_channel_gives_a_chance_each_round() {
        let t0 = Instant::now();
        // Slot 100 ms: reached at the third block (128 ms); persistence 0: the next (171 ms). Then again each 4 blocks.
        let mut a = Access::new(100, 128);
        let t = run(&mut a, t0, 0, 1_000, |_| false, 0.0);
        assert_eq!(t, [180, 350, 520, 690, 860]);
        // The longest persistence: 100 + 200 ms, the 8th block (341 ms).
        let mut a = Access::new(100, 128);
        assert_eq!(run(&mut a, t0, 0, 1_000, |_| false, 1.0), [350, 690]);
        // No slot time: two blocks.
        let mut a = Access::new(0, 255);
        assert_eq!(run(&mut a, t0, 0, 200, |_| false, 1.0), [90, 180]);
    }

    #[test]
    fn a_channel_in_use_starts_it_again() {
        let t0 = Instant::now();
        let mut a = Access::new(100, 128);
        // In use until 2 s: none before; then the slot, from the block the channel was last in use in.
        let t = run(&mut a, t0, 0, 3_000, |t| t < 2_000, 0.5);
        assert!(t[0] >= 2_000 + 200 && t[0] <= 2_000 + 43 + 256 + 10, "{t:?}");
        // In use for a moment between two steps: seen all the same.
        let mut a = Access::new(100, 128);
        assert!(run(&mut a, t0, 0, 170, |_| false, 0.0).is_empty());
        a.in_use();
        assert_eq!(run(&mut a, t0, 170, 300, |_| false, 0.0), [350]);
        // It never sends in a block the channel was in use in, whatever the draw.
        let mut a = Access::new(0, 255);
        assert!(run(&mut a, t0, 0, 5_000, |t| t % 40 == 0, 0.0).is_empty());
    }

    #[test]
    fn nothing_is_counted_while_the_radio_transmits() {
        let t0 = Instant::now();
        let mut a = Access::new(100, 128);
        assert!(run(&mut a, t0, 0, 170, |_| false, 0.0).is_empty());
        a.hold();
        // (the round from the first step after it)
        assert_eq!(run(&mut a, t0, 5_000, 300, |_| false, 0.0), [5_180]);
        // The server held up for a second: at most one chance, not all that went by.
        let mut a = Access::new(0, 255);
        let n = (0..5).filter(|k| a.step(t0 + Duration::from_secs(*k), false, &mut || 0.0)).count();
        assert!(n <= 4);
    }

    /// Two stations waiting for the same channel seldom start together, and every wait is within the bounds.
    #[test]
    fn the_waits_spread() {
        let t0 = Instant::now();
        let mut x = 0.123f64;
        let mut n = [0u32; 6];
        for _ in 0..2_000 {
            let mut a = Access::new(100, 128);
            let mut draw = || {
                x = (x * 9_301.0 + 49_297.0) % 233_280.0;
                x / 233_280.0
            };
            let t = (0..).map(|k| k * 5).find(|&t| a.step(t0 + Duration::from_millis(t), false, &mut draw)).unwrap();
            assert!((170..=350).contains(&t), "{t} ms");
            n[((t - 170) as f64 / 42.67) as usize] += 1;
        }
        assert!(n[..4].iter().all(|&k| k > 200), "{n:?}");
    }
}
