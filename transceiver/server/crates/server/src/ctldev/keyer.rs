//! The paddle keyer for a controller plugged into the server computer: the page's keyer (web/src/engine/keyer.ts)
//! step for step, its timers replaced by `poll` (called every couple of milliseconds by the device's reader). Paddle
//! presses in, key edges out, each stamped with the time it should happen (ms on the server's own clock): the
//! engine plays edges at their spacing, a fixed lead behind, so an element's length is exact whatever the polling
//! does: both of an element's edges go when it starts.
//!
//! PARIS timing (a dit is 1.2 / wpm s); weight moves time from the gaps to the marks (50: a dit's mark equals its
//! gap). Straight: either paddle is the key. Iambic A: at the end of each element the paddles are read: both held,
//! the element opposite the last; one, its element; none, stop. Iambic B: as A, and a press during an element is
//! remembered, as is the opposite paddle held when an element starts.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Straight,
    IambicA,
    IambicB,
}

impl Mode {
    pub fn parse(s: &str) -> Mode {
        match s {
            "straight" => Mode::Straight,
            "iambicA" => Mode::IambicA,
            _ => Mode::IambicB,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paddle {
    Dit,
    Dah,
}

impl Paddle {
    fn i(self) -> usize {
        self as usize
    }
    pub fn other(self) -> Paddle {
        match self {
            Paddle::Dit => Paddle::Dah,
            Paddle::Dah => Paddle::Dit,
        }
    }
}

/// A dit's mark and gap, a dah's mark and the unit, ms.
pub fn element_ms(wpm: f32, weight: u32) -> (f64, f64, f64, f64) {
    let unit = 1200.0 / wpm.clamp(5.0, 60.0) as f64;
    let delta = unit * (weight.clamp(25, 75) as f64 - 50.0) / 50.0;
    (unit + delta, unit - delta, 3.0 * unit + delta, unit)
}

/// How late a poll may come and the next element still start on time (well inside the engine's lead).
const LATE_OK_MS: f64 = 20.0;

/// A key edge: down or up, at (ms).
pub type Edge = (bool, f64);

pub struct Keyer {
    pub mode: Mode,
    pub wpm: f32,
    pub weight: u32,
    held: [bool; 2],
    mem: [bool; 2],
    last: Option<Paddle>,
    /// The element in progress ends (gap included) then; None: idle.
    busy_until: Option<f64>,
    idle_at: f64,
    /// The timer: the end of the element's gap.
    timer: Option<f64>,
    straight_down: bool,
}

impl Default for Keyer {
    fn default() -> Self {
        Keyer {
            mode: Mode::IambicB,
            wpm: 20.0,
            weight: 50,
            held: [false; 2],
            mem: [false; 2],
            last: None,
            busy_until: None,
            idle_at: f64::NEG_INFINITY,
            timer: None,
            straight_down: false,
        }
    }
}

impl Keyer {
    /// A paddle (swapped already) down or up at `now`.
    pub fn paddle(&mut self, p: Paddle, down: bool, now: f64, out: &mut Vec<Edge>) {
        if self.held[p.i()] == down {
            return;
        }
        self.held[p.i()] = down;
        if self.mode == Mode::Straight {
            let k = self.held[0] || self.held[1];
            if k != self.straight_down {
                self.straight_down = k;
                out.push((k, now));
            }
            return;
        }
        if !down {
            return;
        }
        if self.busy_until.is_some() {
            if self.mode == Mode::IambicB {
                self.mem[p.i()] = true;
            }
            return;
        }
        self.element(now, out);
    }

    /// The timer, if due.
    pub fn poll(&mut self, now: f64, out: &mut Vec<Edge>) {
        let Some(end) = self.timer else { return };
        if now < end {
            return;
        }
        self.timer = None;
        self.element(if now - end < LATE_OK_MS { end } else { now }, out);
    }

    /// Both paddles up and anything queued dropped (an element already sent still plays; a straight key goes up).
    pub fn stop(&mut self, now: f64, out: &mut Vec<Edge>) {
        self.held = [false; 2];
        self.mem = [false; 2];
        self.timer = None;
        self.busy_until = None;
        if self.straight_down {
            self.straight_down = false;
            out.push((false, now));
        }
    }

    /// Sending (an element or its gap), or the straight key down.
    pub fn busy(&self) -> bool {
        self.busy_until.is_some() || self.straight_down
    }

    fn element(&mut self, t0: f64, out: &mut Vec<Edge>) {
        let dit = self.held[0] || self.mem[0];
        let dah = self.held[1] || self.mem[1];
        self.mem = [false; 2];
        let next = match (dit, dah) {
            (true, true) => Some(if self.last == Some(Paddle::Dit) {
                Paddle::Dah
            } else {
                Paddle::Dit
            }),
            (true, false) => Some(Paddle::Dit),
            (false, true) => Some(Paddle::Dah),
            _ => None,
        };
        let Some(next) = next else {
            self.busy_until = None;
            self.idle_at = t0;
            self.last = None;
            return;
        };
        let (d, gap, dah_ms, _) = element_ms(self.wpm, self.weight);
        let mark = if next == Paddle::Dit { d } else { dah_ms };
        out.push((true, t0));
        out.push((false, t0 + mark));
        self.last = Some(next);
        if self.mode == Mode::IambicB && self.held[next.other().i()] {
            self.mem[next.other().i()] = true;
        }
        let end = t0 + mark + gap;
        self.busy_until = Some(end);
        self.timer = Some(end);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keyer(mode: Mode) -> Keyer {
        Keyer {
            mode,
            ..Keyer::default()
        }
    }

    #[test]
    fn times_elements_by_speed_and_weight() {
        assert_eq!(element_ms(20.0, 50), (60.0, 60.0, 180.0, 60.0));
        let (d, g, _, _) = element_ms(20.0, 75);
        assert_eq!((d, g), (90.0, 30.0));
        assert_eq!(element_ms(100.0, 50).3, 20.0, "speed clamped to 60");
    }

    #[test]
    fn a_dit_and_its_gap_then_idle() {
        let mut k = keyer(Mode::IambicB);
        let mut e = vec![];
        k.paddle(Paddle::Dit, true, 0.0, &mut e);
        k.paddle(Paddle::Dit, false, 10.0, &mut e);
        assert_eq!(e, vec![(true, 0.0), (false, 60.0)]);
        assert!(k.busy());
        k.poll(100.0, &mut e);
        assert_eq!(e.len(), 2, "not yet due");
        k.poll(121.0, &mut e);
        assert_eq!(e.len(), 2);
        assert!(!k.busy());
    }

    #[test]
    fn held_repeats_on_schedule_even_polled_late() {
        let mut k = keyer(Mode::IambicA);
        let mut e = vec![];
        k.paddle(Paddle::Dah, true, 0.0, &mut e);
        k.poll(245.0, &mut e);
        assert_eq!(e, vec![(true, 0.0), (false, 180.0), (true, 240.0), (false, 420.0)]);
    }

    #[test]
    fn a_squeeze_in_b_adds_the_opposite_element_and_not_in_a() {
        for (mode, want) in [(Mode::IambicB, 4), (Mode::IambicA, 2)] {
            let mut k = keyer(mode);
            let mut e = vec![];
            k.paddle(Paddle::Dit, true, 0.0, &mut e);
            k.paddle(Paddle::Dah, true, 10.0, &mut e);
            k.paddle(Paddle::Dit, false, 50.0, &mut e);
            k.paddle(Paddle::Dah, false, 55.0, &mut e);
            k.poll(120.0, &mut e);
            k.poll(400.0, &mut e);
            assert_eq!(e.len(), want, "{mode:?}: {e:?}");
            if mode == Mode::IambicB {
                assert_eq!(e[2..], [(true, 120.0), (false, 300.0)]);
            }
        }
    }

    #[test]
    fn both_held_alternate() {
        let mut k = keyer(Mode::IambicA);
        let mut e = vec![];
        k.paddle(Paddle::Dit, true, 0.0, &mut e);
        k.paddle(Paddle::Dah, true, 1.0, &mut e);
        k.poll(120.0, &mut e);
        k.poll(360.0, &mut e);
        assert_eq!(
            e.iter().filter(|x| x.0).map(|x| x.1).collect::<Vec<_>>(),
            vec![0.0, 120.0, 360.0]
        );
        assert_eq!(e[3].1 - e[2].1, 180.0, "the second a dah");
    }

    #[test]
    fn straight_is_the_key_and_stop_lets_go() {
        let mut k = keyer(Mode::Straight);
        let mut e = vec![];
        k.paddle(Paddle::Dit, true, 5.0, &mut e);
        k.paddle(Paddle::Dit, false, 40.0, &mut e);
        k.paddle(Paddle::Dit, true, 50.0, &mut e);
        assert!(k.busy());
        k.stop(70.0, &mut e);
        assert_eq!(e, vec![(true, 5.0), (false, 40.0), (true, 50.0), (false, 70.0)]);
        assert!(!k.busy());
        // An iambic element under way: nothing more queued after a stop.
        let mut k = keyer(Mode::IambicB);
        let mut e = vec![];
        k.paddle(Paddle::Dah, true, 0.0, &mut e);
        k.stop(10.0, &mut e);
        k.poll(1_000.0, &mut e);
        assert_eq!(e.len(), 2);
    }
}
