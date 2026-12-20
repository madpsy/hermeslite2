//! An Airspy HF+ (HF+ Dual Port, HF+ Discovery) as a `Backend`: libairspyhf through the `airspyhf` crate (built in,
//! with libusb: nothing to install). Its settings are the crate's `Gain` as JSON (its AGC and threshold, or its
//! attenuator, and its preamp). Its full scale in dBm is the crate's placeholder: unmeasured, so each one's
//! calibration (in its saved entry) is what makes its levels right.

use super::{Backend, Blk, DevState, Opener, Win};
use airspyhf::{Block, Device, Gain, Library, Options, Stream, Window};
use crossbeam_channel::{Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::Duration;

pub struct AirspyHf {
    lib: Library,
    dev: Device,
    gain: Gain,
    stream: Option<Stream>,
    blocks: Option<Receiver<Block>>,
    removed: bool,
}

/// The key for one: "airspyhf:<serial>".
pub fn key(serial: &str) -> String {
    format!("airspyhf:{serial}")
}

/// Opens the one with this serial (each time it's needed).
pub fn opener(serial: String) -> Opener {
    opener_in(Library::system(), serial)
}

/// The same through another library (a pretend one, in tests).
pub fn opener_in(lib: Library, serial: String) -> Opener {
    Arc::new(move || {
        let devs = lib.devices().map_err(|e| e.to_string())?;
        let dev = devs
            .into_iter()
            .find(|d| d.serial.eq_ignore_ascii_case(&serial))
            .ok_or_else(|| format!("Airspy HF+ {serial} isn't plugged in"))?;
        if dev.in_use && !dev.streaming_here {
            return Err(format!("Airspy HF+ {serial} is in use by another program"));
        }
        Ok(Box::new(AirspyHf {
            lib: lib.clone(),
            dev,
            gain: Gain::default(),
            stream: None,
            blocks: None,
            removed: false,
        }) as Box<dyn Backend>)
    })
}

fn win(w: &Window) -> Win {
    Win { center_hz: w.center_hz, rate: w.rate, lo_hz: w.usable_lo_hz, hi_hz: w.usable_hi_hz, dc_hz: w.dc_hz }
}

fn window(w: &Win) -> Window {
    Window::at(w.rate.round() as u32, w.dc_hz.is_none(), w.center_hz)
}

impl Backend for AirspyHf {
    fn name(&self) -> String {
        format!("Airspy HF+ {}", self.dev.serial)
    }

    fn plan(&self, lo_hz: f64, hi_hz: f64) -> Option<Win> {
        self.dev.plan(lo_hz, hi_hz).ok().map(|w| win(&w))
    }

    fn start(&mut self, w: &Win) -> Result<(), String> {
        if let Some(s) = self.stream.take() {
            s.close();
        }
        let s = Stream::open_in(&self.lib, &self.dev, &window(w), &self.gain, &Options::default())
            .map_err(|e| e.to_string())?;
        self.blocks = Some(s.blocks());
        self.stream = Some(s);
        self.removed = false;
        Ok(())
    }

    fn retune(&mut self, w: &Win) -> Result<(), String> {
        match self.stream.as_ref() {
            Some(s) => s.retune(&window(w)).map_err(|e| e.to_string()),
            None => self.start(w),
        }
    }

    fn recv(&mut self, timeout: Duration) -> Option<Blk> {
        let rx = self.blocks.as_ref()?;
        match rx.recv_timeout(timeout) {
            Ok(b) => Some(Blk {
                shared: None,
                first_sample: b.first_sample,
                iq: b.iq,
                center_hz: b.center_hz,
                gain_db: b.gain_db,
                overload: b.overload,
            }),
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
                    gain_db: st.gain_db,
                    overload: false,
                    dropped: st.dropped + st.queue_dropped,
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
            "{} lost by the device, {} not taken in time, {} gaps, {:.0} S/s measured",
            st.dropped, st.queue_dropped, st.gaps, st.measured_rate
        )
    }

    fn configure(&mut self, settings: &str) -> Result<(), String> {
        let g: Gain = if settings.trim().is_empty() {
            Gain::default()
        } else {
            serde_json::from_str(settings).map_err(|e| format!("its settings: {e}"))?
        };
        g.validate().map_err(|e| e.to_string())?;
        self.gain = g;
        match self.stream.as_ref() {
            Some(s) => s.set_gain(&self.gain).map_err(|e| e.to_string()),
            None => Ok(()),
        }
    }

    fn stop(&mut self) {
        self.blocks = None;
        if let Some(s) = self.stream.take() {
            s.close();
        }
    }

    fn fs_dbm(&self) -> f32 {
        airspyhf::FULL_SCALE_DBM
    }
}
