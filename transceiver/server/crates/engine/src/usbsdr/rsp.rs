//! An SDRplay RSP (any model; an RSPduo's tuners each one) as a `Backend`: the SDRplay API through the `sdrplay`
//! crate (loaded when first wanted: SDRplay's own API service, or OpenRSP's). Its settings are the crate's `Gain` as
//! JSON (the AGC, the IF gain reduction, the LNA state, the antenna, notches and bias-T). An RSPduo's two tuners
//! can run at once (dual-tuner mode), each with a narrower window then. Levels: the API's gain ahead of the ADC,
//! full scale at 0 dB of it taken as 0 dBm (as ka9q-radio takes it), so each one's calibration makes its levels
//! right. A retune and a change of settings are made by a thread of its own: in dual-tuner mode the API takes about
//! a second over each, and the device's thread must go on taking samples meanwhile.

use super::{Backend, Blk, DevState, Opener, Win};
use crossbeam_channel::{Receiver, RecvTimeoutError};
use parking_lot::{Condvar, Mutex};
use sdrplay::{Block, Device, Gain, Sdrplay, Stream, Window};
use std::sync::Arc;
use std::time::Duration;

/// Full scale (dBm) at 0 dB of the API's gain: not measured; each one's calibration corrects it.
pub const FULL_SCALE_DBM: f32 = 0.0;

pub struct Rsp {
    api: Sdrplay,
    dev: Device,
    gain: Gain,
    /// The windows planned (the last few), so one the engine gives back is made again with its format.
    planned: Mutex<Vec<Window>>,
    stream: Option<Arc<Stream>>,
    ctl: Option<Ctl>,
    blocks: Option<Receiver<Block>>,
    last_gain: f32,
    removed: bool,
}

/// The key for one: "sdrplay:<serial>:<tuner>" (tuner 0: a model with one).
pub fn key(serial: &str, tuner: Option<u8>) -> String {
    format!("sdrplay:{serial}:{}", tuner.unwrap_or(0))
}

/// A key's serial and tuner.
pub fn parse_key(key: &str) -> Option<(String, Option<u8>)> {
    let rest = key.strip_prefix("sdrplay:")?;
    let (serial, tuner) = rest.rsplit_once(':')?;
    let tuner: u8 = tuner.parse().ok()?;
    if serial.is_empty() || tuner > 2 {
        return None;
    }
    Some((serial.to_string(), (tuner != 0).then_some(tuner)))
}

/// Opens the one with this key (each time it's needed: an RSPduo's other tuner may be streaming here by then).
pub fn opener(key: String) -> Opener {
    opener_in(Sdrplay::system(), key)
}

/// The same through another API (a pretend one, in tests).
pub fn opener_in(api: Sdrplay, key: String) -> Opener {
    Arc::new(move || {
        let (serial, tuner) = parse_key(&key).ok_or_else(|| format!("{key}: not an RSP's key"))?;
        let devs = api.devices().map_err(|e| e.to_string())?;
        let dev =
            devs.into_iter().find(|d| d.serial.eq_ignore_ascii_case(&serial) && d.tuner == tuner).ok_or_else(|| {
                match tuner {
                    Some(t) => format!("RSP {serial} (tuner {t}) isn't plugged in"),
                    None => format!("RSP {serial} isn't plugged in"),
                }
            })?;
        if dev.in_use {
            return Err(format!("{} is in use by another program", dev.name()));
        }
        Ok(Box::new(Rsp {
            api: api.clone(),
            dev,
            gain: Gain::default(),
            planned: Mutex::new(Vec::new()),
            stream: None,
            ctl: None,
            blocks: None,
            last_gain: f32::NAN,
            removed: false,
        }) as Box<dyn Backend>)
    })
}

/// The thread that retunes and sets the gain: the latest of each asked for, in turn (a retune first); a failure kept
/// for the device's thread.
struct Ctl {
    shared: Arc<CtlShared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[derive(Default)]
struct Pending {
    retune: Option<Window>,
    gain: Option<Gain>,
    busy: bool,
    quit: bool,
    fault: Option<String>,
}

#[derive(Default)]
struct CtlShared {
    p: Mutex<Pending>,
    cv: Condvar,
}

impl Ctl {
    fn new(stream: Arc<Stream>, name: String) -> Ctl {
        let shared = Arc::new(CtlShared::default());
        let sh = shared.clone();
        let thread = std::thread::Builder::new()
            .name("rsp-ctl".into())
            .spawn(move || {
                loop {
                    let (w, g) = {
                        let mut p = sh.p.lock();
                        while !p.quit && p.retune.is_none() && p.gain.is_none() {
                            p.busy = false;
                            sh.cv.notify_all();
                            sh.cv.wait(&mut p);
                        }
                        if p.quit {
                            return;
                        }
                        p.busy = true;
                        (p.retune.take(), p.gain.take())
                    };
                    let mut fault = None;
                    if let Some(w) = w
                        && let Err(e) = stream.retune(&w)
                    {
                        fault = Some(e.to_string());
                    }
                    if let Some(g) = g
                        && let Err(e) = stream.set_gain(&g)
                    {
                        // (settings it won't take: said, the stream carries on as it was)
                        tracing::info!("{name}: its settings: {e}");
                    }
                    if fault.is_some() {
                        sh.p.lock().fault = fault;
                    }
                }
            })
            .expect("a thread");
        Ctl { shared, thread: Some(thread) }
    }

    fn ask(&self, f: impl FnOnce(&mut Pending)) {
        let mut p = self.shared.p.lock();
        f(&mut p);
        self.shared.cv.notify_all();
    }
}

impl Drop for Ctl {
    fn drop(&mut self) {
        self.ask(|p| p.quit = true);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn win(w: &Window) -> Win {
    Win { center_hz: w.center_hz, rate: w.rate, lo_hz: w.usable_lo_hz, hi_hz: w.usable_hi_hz, dc_hz: w.dc_hz }
}

impl Rsp {
    /// The crate's window for one the engine gives back: one planned, moved to its centre.
    fn window(&self, w: &Win) -> Result<Window, String> {
        let planned = self.planned.lock();
        let p = planned
            .iter()
            .rev()
            .find(|p| p.rate == w.rate && p.dc_hz.is_some() == w.dc_hz.is_some())
            .ok_or("a window this RSP didn't plan")?;
        Ok(Window::new(p.format(), w.center_hz))
    }
}

impl Backend for Rsp {
    fn name(&self) -> String {
        self.dev.name()
    }

    fn plan(&self, lo_hz: f64, hi_hz: f64) -> Option<Win> {
        let w = self.api.plan(&self.dev, lo_hz, hi_hz)?;
        let out = win(&w);
        let mut p = self.planned.lock();
        p.push(w);
        if p.len() > 16 {
            p.remove(0);
        }
        Some(out)
    }

    fn start(&mut self, w: &Win) -> Result<(), String> {
        self.stop();
        let cw = self.window(w)?;
        let s = Arc::new(self.api.open(&self.dev, &cw, &self.gain).map_err(|e| e.to_string())?);
        self.blocks = Some(s.blocks());
        self.ctl = Some(Ctl::new(s.clone(), self.dev.name()));
        self.stream = Some(s);
        self.removed = false;
        Ok(())
    }

    /// Asked of its thread: the blocks say their window once it's there.
    fn retune(&mut self, w: &Win) -> Result<(), String> {
        let cw = match self.window(w) {
            Ok(cw) => cw,
            Err(_) => return self.start(w),
        };
        match self.ctl.as_ref() {
            Some(c) => {
                c.ask(|p| p.retune = Some(cw));
                Ok(())
            }
            None => self.start(w),
        }
    }

    fn paired_rate(&self) -> Option<f64> {
        self.dev.tuner.map(|_| sdrplay::LOW_IF.rate)
    }

    fn fault(&mut self) -> Option<String> {
        self.ctl.as_ref()?.shared.p.lock().fault.take()
    }

    fn recv(&mut self, timeout: Duration) -> Option<Blk> {
        let rx = self.blocks.as_ref()?;
        match rx.recv_timeout(timeout) {
            Ok(b) => {
                // (the API says its gain a little after the first samples: the last one known meanwhile)
                if b.gain_db.is_finite() {
                    self.last_gain = b.gain_db;
                }
                Some(Blk {
                    first_sample: b.first_sample,
                    shared: self.dev.tuner.map(|_| b.shared),
                    iq: b.iq,
                    center_hz: b.center_hz,
                    gain_db: if self.last_gain.is_finite() { self.last_gain } else { 0.0 },
                    overload: b.overload,
                })
            }
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => {
                self.removed = true;
                None
            }
        }
    }

    fn state(&self) -> DevState {
        match self.stream.as_ref() {
            Some(s) => {
                let st = s.status();
                DevState {
                    gain_db: if st.gain_db.is_finite() { st.gain_db } else { self.last_gain.max(0.0) },
                    overload: st.overload,
                    dropped: st.samples_dropped,
                    removed: self.removed || st.removed,
                }
            }
            None => DevState { removed: self.removed, ..DevState::default() },
        }
    }

    fn keeping_up(&self) -> String {
        let Some(s) = self.stream.as_ref() else { return String::new() };
        let st = s.status();
        format!(
            "its callbacks {:.0}% busy, the longest {:.1} ms; {} gaps from the API, {:.0} S/s measured",
            st.callback_busy * 100.0,
            st.callback_max_ms,
            st.gaps,
            st.measured_rate
        )
    }

    fn configure(&mut self, settings: &str) -> Result<(), String> {
        self.gain = parse_settings(settings)?;
        if let Some(c) = self.ctl.as_ref() {
            let g = self.gain.clone();
            c.ask(|p| p.gain = Some(g));
        }
        Ok(())
    }

    fn stop(&mut self) {
        // (its thread first: done with what it was doing, it lets the stream go)
        self.ctl = None;
        self.blocks = None;
        self.stream = None;
    }

    fn fs_dbm(&self) -> f32 {
        FULL_SCALE_DBM
    }
}

/// Settings as saved: the crate's `Gain` as JSON (empty: its defaults), the IF gain reduction within its range.
pub fn parse_settings(settings: &str) -> Result<Gain, String> {
    if settings.trim().is_empty() {
        return Ok(Gain::default());
    }
    let g: Gain = serde_json::from_str(settings).map_err(|e| format!("its settings: {e}"))?;
    if !(sdrplay::GR_MIN..=sdrplay::GR_MAX).contains(&g.gr_db) {
        return Err(format!("the IF gain reduction is {} to {} dB, not {}", sdrplay::GR_MIN, sdrplay::GR_MAX, g.gr_db));
    }
    Ok(g)
}
