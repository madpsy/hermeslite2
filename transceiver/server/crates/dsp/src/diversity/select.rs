//! Selection diversity: whichever of A and B′ has the better SNR in the passband, without flapping.

/// The rules against flapping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rules {
    /// The other must be this much better (dB)...
    pub margin_db: f64,
    /// ...without a break for this long (s)...
    pub hold_s: f64,
    /// ...and this long since the last switch (s).
    pub dwell_s: f64,
}

/// Which receiver is heard. Each passband's power is smoothed (exponentially, over `tau`), each receiver's SNR taken
/// against its own noise floor in the band; the other receiver takes over when it leads by `margin_db` without a
/// break for `hold_s`, and not within `dwell_s` of the last switch. A selected B that drops out (its samples
/// missing) gives way to A at once.
#[derive(Clone, Debug)]
pub struct Selector {
    pub selected_b: bool,
    pub switches: u64,
    /// The stream time (s) of the last switch.
    pub last_switch_t: Option<f64>,
    lead_s: f64,
    since_s: f64,
    pa: Option<f64>,
    pb: Option<f64>,
    /// The smoothed SNRs (dB) last worked out: A's and B′'s.
    pub snr_db: (f64, f64),
}

impl Default for Selector {
    fn default() -> Selector {
        Selector {
            selected_b: false,
            switches: 0,
            last_switch_t: None,
            lead_s: 0.0,
            since_s: f64::INFINITY,
            pa: None,
            pb: None,
            snr_db: (0.0, 0.0),
        }
    }
}

fn snr_db(p: f64, n: f64) -> f64 {
    10.0 * ((p - n) / n.max(1e-30)).max(1e-3).log10()
}

impl Selector {
    /// One analyser frame: the passband's powers in it (A, B′) and each one's noise in the band, `dt` since the last
    /// frame, the smoothing `tau` (s), at stream time `t`. True when it switched.
    #[allow(clippy::too_many_arguments)]
    pub fn frame(&mut self, pa: f64, pb: f64, na: f64, nb: f64, dt: f64, tau: f64, rules: &Rules, t: f64) -> bool {
        let k = 1.0 - (-dt / tau.max(1e-3)).exp();
        let sm = |old: Option<f64>, new: f64| Some(old.map_or(new, |o| o + k * (new - o)));
        self.pa = sm(self.pa, pa);
        self.pb = sm(self.pb, pb);
        self.snr_db = (snr_db(self.pa.unwrap(), na), snr_db(self.pb.unwrap(), nb));
        self.decide(self.snr_db.0, self.snr_db.1, dt, rules, t)
    }

    /// The rules on SNRs already smoothed: true when it switched.
    pub fn decide(&mut self, snr_a: f64, snr_b: f64, dt: f64, rules: &Rules, t: f64) -> bool {
        self.since_s += dt;
        let lead = if self.selected_b { snr_a - snr_b } else { snr_b - snr_a };
        if lead >= rules.margin_db {
            self.lead_s += dt;
        } else {
            self.lead_s = 0.0;
        }
        // (a hair's grace for frames' durations adding up)
        if self.lead_s >= rules.hold_s - 1e-9 && self.since_s >= rules.dwell_s - 1e-9 {
            self.switch(t);
            return true;
        }
        false
    }

    /// The selected B dropped out: to A at once, whatever the dwell. True when it switched.
    pub fn dropout(&mut self, t: f64) -> bool {
        if !self.selected_b {
            return false;
        }
        self.switch(t);
        true
    }

    fn switch(&mut self, t: f64) {
        self.selected_b = !self.selected_b;
        self.lead_s = 0.0;
        self.since_s = 0.0;
        self.switches += 1;
        self.last_switch_t = Some(t);
    }

    /// The smoothed powers start afresh (the spectra were cleared): the choice stands.
    pub fn reset_smoothing(&mut self) {
        self.pa = None;
        self.pb = None;
        self.lead_s = 0.0;
    }
}
