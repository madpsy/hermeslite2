//! SO2R's interlock: two radios (each in a session of its own), one transmitter at a time. The board says which radio
//! has the TX focus and which, if either, holds the transmitter; each engine has a seat on it (radio 1, 2, or none:
//! not one of the pair). A radio keys only with the focus and only while the other isn't transmitting: every keying
//! path goes through the transmitter's `key`, which asks the board for the transmitter (atomically, so two radios
//! keying at once can't both have it) and gives it back once it's idle again. The focus moves only while neither is
//! transmitting. Nothing here keys, and nothing keys again by itself once refused.

use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

/// Where the pair stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Board {
    /// SO2R in use (off: no seat is refused anything).
    pub on: bool,
    /// The radio that may transmit: 1 or 2.
    pub focus: u8,
    /// The radio transmitting (keyed, or keying or ending an over): 0 neither.
    pub claim: u8,
}

impl Default for Board {
    fn default() -> Board {
        Board { on: false, focus: 1, claim: 0 }
    }
}

/// The board, shared by the pair's seats.
#[derive(Debug)]
pub struct Shared {
    b: Mutex<Board>,
}

impl Default for Shared {
    fn default() -> Shared {
        Shared::new()
    }
}

impl Shared {
    pub const fn new() -> Shared {
        Shared { b: Mutex::new(Board { on: false, focus: 1, claim: 0 }) }
    }

    pub fn get(&self) -> Board {
        *self.b.lock()
    }

    pub fn set_on(&self, on: bool) {
        self.b.lock().on = on;
    }

    /// The TX focus to radio `n` (1 or 2): refused while the other one transmits (to the one transmitting, nothing to
    /// do). Never keys.
    pub fn set_focus(&self, n: u8) -> Result<(), String> {
        if !(1..=2).contains(&n) {
            return Err("the TX focus is radio 1 or 2".into());
        }
        let mut b = self.b.lock();
        if b.claim != 0 && b.claim != n {
            return Err(format!("not while radio {} is transmitting", b.claim));
        }
        b.focus = n;
        Ok(())
    }

    fn refusal(&self, n: u8) -> Option<String> {
        refusal(&self.b.lock(), n)
    }

    fn claim(&self, n: u8) -> Option<String> {
        let mut b = self.b.lock();
        let r = refusal(&b, n);
        if r.is_none() && b.on {
            b.claim = n;
        }
        r
    }

    fn release(&self, n: u8) {
        let mut b = self.b.lock();
        if b.claim == n {
            b.claim = 0;
        }
    }
}

/// Why radio `n` can't transmit now (None: it can, or it isn't one of the pair, or SO2R is off).
fn refusal(b: &Board, n: u8) -> Option<String> {
    if !b.on || n == 0 {
        return None;
    }
    let other = 3 - n;
    if b.claim == other {
        return Some(format!("radio {other} is transmitting (SO2R: one transmitter at a time)"));
    }
    if b.focus != n {
        return Some(format!("radio {other} has the TX focus (SO2R): move it here (TX{n}) to transmit"));
    }
    None
}

/// The server's board: one SO2R pair.
pub fn board() -> Arc<Shared> {
    static B: std::sync::OnceLock<Arc<Shared>> = std::sync::OnceLock::new();
    B.get_or_init(|| Arc::new(Shared::new())).clone()
}

/// An engine's seat: which radio of the pair it is (0: not one), on the server's board.
#[derive(Debug)]
pub struct Seat {
    n: AtomicU8,
    board: Arc<Shared>,
    /// It holds the transmitter on the board.
    held: AtomicBool,
}

impl Default for Seat {
    fn default() -> Seat {
        Seat::on(board())
    }
}

impl Seat {
    pub fn on(board: Arc<Shared>) -> Seat {
        Seat { n: AtomicU8::new(0), board, held: AtomicBool::new(false) }
    }

    /// Which radio of the pair this is (0: not one). Changing it gives back the transmitter if it held it (the
    /// engine's own release follows as soon as it's idle).
    pub fn set(&self, n: u8) {
        let n = if n <= 2 { n } else { 0 };
        let was = self.n.swap(n, Ordering::SeqCst);
        if was != n && was != 0 && self.held.swap(false, Ordering::SeqCst) {
            self.board.release(was);
        }
    }

    pub fn n(&self) -> u8 {
        self.n.load(Ordering::SeqCst)
    }

    /// Why this radio can't transmit now, for the TX status (asks nothing of the board).
    pub fn refusal(&self) -> Option<String> {
        self.board.refusal(self.n())
    }

    /// About to key: the transmitter taken on the board, or why not.
    pub fn claim(&self) -> Option<String> {
        let n = self.n();
        let r = self.board.claim(n);
        if r.is_none() && n != 0 {
            self.held.store(true, Ordering::SeqCst);
        }
        r
    }

    /// Idle again: the transmitter given back (cheap when it isn't held).
    pub fn release(&self) {
        if self.held.swap(false, Ordering::SeqCst) {
            self.board.release(self.n());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> (Arc<Shared>, Seat, Seat, Seat) {
        let b = Arc::new(Shared::new());
        let (a, c, none) = (Seat::on(b.clone()), Seat::on(b.clone()), Seat::on(b.clone()));
        a.set(1);
        c.set(2);
        (b, a, c, none)
    }

    #[test]
    fn off_nothing_is_refused() {
        let (b, a, c, none) = pair();
        assert_eq!((a.claim(), c.claim(), none.claim()), (None, None, None));
        assert_eq!(b.get().claim, 0, "off: no claims kept");
    }

    #[test]
    fn only_the_radio_with_the_focus_keys_and_one_at_a_time() {
        let (b, a, c, none) = pair();
        b.set_on(true);
        assert_eq!(b.get().focus, 1, "radio 1 to begin with");
        assert!(c.refusal().unwrap().contains("radio 1 has the TX focus"));
        assert!(c.claim().unwrap().contains("TX2"));
        assert_eq!(none.claim(), None, "not one of the pair: as before");
        assert_eq!(a.claim(), None);
        assert_eq!(b.get().claim, 1);
        // the focus doesn't move while radio 1 transmits (to radio 1: nothing to do)
        assert_eq!(b.set_focus(2).unwrap_err(), "not while radio 1 is transmitting");
        assert_eq!(b.set_focus(1), Ok(()));
        a.release();
        assert_eq!(b.get().claim, 0);
        // moved: radio 1 is refused now, and nothing keys by itself
        b.set_focus(2).unwrap();
        assert!(a.claim().unwrap().contains("radio 2 has the TX focus"));
        assert_eq!(c.claim(), None);
        assert!(a.refusal().unwrap().contains("radio 2 is transmitting"));
        assert_eq!(b.get(), Board { on: true, focus: 2, claim: 2 });
        assert!(b.set_focus(3).is_err());
        // a seat moved off the pair gives the transmitter back
        c.set(0);
        assert_eq!(b.get().claim, 0);
        c.release();
        assert_eq!(b.get().claim, 0);
    }

    #[test]
    fn two_radios_keying_at_once_cant_both_have_it() {
        let b = Arc::new(Shared::new());
        b.set_on(true);
        let seats: Vec<Arc<Seat>> = (1..=2u8)
            .map(|n| {
                let s = Arc::new(Seat::on(b.clone()));
                s.set(n);
                s
            })
            .collect();
        for _ in 0..200 {
            // (either may have the focus: the one without it is refused; never both keyed)
            let hs: Vec<_> = seats
                .iter()
                .map(|s| {
                    let s = s.clone();
                    std::thread::spawn(move || s.claim().is_none())
                })
                .collect();
            let won = hs.into_iter().map(|h| h.join().unwrap()).filter(|&w| w).count();
            assert!(won <= 1);
            for s in &seats {
                s.release();
            }
        }
    }
}
