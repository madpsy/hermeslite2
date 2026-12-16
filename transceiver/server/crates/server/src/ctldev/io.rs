//! Finding the server computer's controllers: every few seconds the E-Coder panels (HID: Linux hidraw, macOS IOKit,
//! Windows) and the MIDI inputs (ALSA, CoreMIDI, WinMM) there are looked for and listed; one is opened only while it
//! serves a radio, and closed when it's let go or gone (what it keyed let go): macOS gives a HID device to one program
//! and Windows a MIDI input, so a browser on this computer can have one the server doesn't use. Each E-Coder has a reader thread of its own: its reports in, the keyer polled between them,
//! its output byte written when the page applying it sends one. On Linux the service's user needs to read
//! /dev/hidraw* (the installer's udev rule for 1fc9:0003) and to be in the audio group for MIDI.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use tokio::sync::watch;

use super::{CtlDevs, Kind, ecoder, midi};

const SCAN: Duration = Duration::from_secs(3);

/// Look for controllers until the server stops.
pub fn start(hub: Arc<CtlDevs>, stopping: watch::Receiver<bool>) {
    let r = std::thread::Builder::new()
        .name("controllers".into())
        .spawn(move || scan(hub, stopping));
    if let Err(e) = r {
        tracing::warn!("controllers: can't look for them: {e}");
    }
}

fn scan(hub: Arc<CtlDevs>, stopping: watch::Receiver<bool>) {
    let mut hid = hidapi::HidApi::new().map_err(|e| e.to_string());
    let open: Arc<Mutex<HashSet<String>>> = Arc::default();
    let alive = Arc::new(AtomicBool::new(true));
    let mut midis: HashMap<String, midir::MidiInputConnection<()>> = HashMap::new();
    let mut present: HashSet<String> = HashSet::new();
    let mut errors: Vec<String> = vec![];
    while !*stopping.borrow() {
        errors.clear();
        match hid.as_mut() {
            Ok(api) => {
                if let Err(e) = api
                    .reset_devices()
                    .and_then(|_| api.add_devices(ecoder::VENDOR, ecoder::PRODUCT))
                {
                    errors.push(format!("HID: {e}"));
                } else {
                    let found: Vec<(String, std::ffi::CString)> = api
                        .device_list()
                        .filter(|d| {
                            d.vendor_id() == ecoder::VENDOR
                                && d.product_id() == ecoder::PRODUCT
                                && (d.usage_page() == 0 || d.usage_page() == ecoder::USAGE_PAGE)
                        })
                        .map(|d| {
                            let id = match d.serial_number().map(str::trim).filter(|s| !s.is_empty()) {
                                Some(s) => format!("ecoder:{s}"),
                                None => format!("ecoder:{}", d.path().to_string_lossy()),
                            };
                            (id, d.path().to_owned())
                        })
                        .collect();
                    let now: HashSet<&String> = found.iter().map(|(id, _)| id).collect();
                    for id in present.iter().filter(|id| !now.contains(id) && !open.lock().contains(*id)).cloned().collect::<Vec<_>>() {
                        present.remove(&id);
                        hub.removed(&id);
                    }
                    for (id, path) in found {
                        if present.insert(id.clone()) {
                            hub.added(&id, Kind::Ecoder, "E-Coder panel", None);
                        }
                        if open.lock().contains(&id) || !hub.wanted(&id) {
                            continue;
                        }
                        match api.open_path(&path) {
                            Ok(dev) => {
                                open.lock().insert(id.clone());
                                let (hub, open, alive) = (hub.clone(), open.clone(), alive.clone());
                                let _ = std::thread::Builder::new().name("e-coder".into()).spawn(move || {
                                    read(&hub, &id, dev, &alive);
                                    hub.opened(&id, None);
                                    open.lock().remove(&id);
                                });
                            }
                            Err(e) => errors.push(format!(
                                "E-Coder at {}: {e} (on Linux: the udev rule, install-linux.sh adds it)",
                                path.to_string_lossy()
                            )),
                        }
                    }
                }
            }
            Err(e) => errors.push(format!("HID: {e}")),
        }
        if let Err(e) = scan_midi(&hub, &mut midis) {
            errors.push(format!("MIDI: {e}"));
        }
        hub.set_error(errors.join("; "));
        for _ in 0..(SCAN.as_millis() / 100) {
            if *stopping.borrow() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    alive.store(false, Ordering::Relaxed);
    for (id, c) in midis.drain() {
        c.close();
        hub.removed(&id);
    }
}

/// An E-Coder's reports until it goes (or the server stops: its lights out then). Reads time out every couple of
/// milliseconds for the keyer's timer and the output byte.
fn read(hub: &CtlDevs, id: &str, dev: hidapi::HidDevice, alive: &AtomicBool) {
    let (tx, rx) = std::sync::mpsc::channel::<u8>();
    hub.opened(id, Some(tx));
    tracing::info!("E-Coder {id}: opened (it serves a radio)");
    let mut buf = [0u8; 64];
    // (as its maker's software does at open: all off; the page applying it sets them)
    let _ = dev.write(&[0, 0]);
    while alive.load(Ordering::Relaxed) && hub.wanted(id) {
        match dev.read_timeout(&mut buf, 2) {
            Ok(0) => {}
            Ok(n) => hub.input(id, &buf[..n]),
            Err(e) => {
                tracing::info!("E-Coder {id}: {e}");
                break;
            }
        }
        hub.poll(id);
        if let Some(b) = rx.try_iter().last()
            && let Err(e) = dev.write(&[0, b])
        {
            tracing::info!("E-Coder {id}: {e}");
            break;
        }
    }
    let _ = dev.write(&[0, 0]);
}

fn scan_midi(hub: &Arc<CtlDevs>, open: &mut HashMap<String, midir::MidiInputConnection<()>>) -> Result<(), String> {
    let m = midir::MidiInput::new("hl2trx").map_err(|e| e.to_string())?;
    let ports: Vec<(String, midir::MidiInputPort)> = m
        .ports()
        .into_iter()
        .filter_map(|p| {
            m.port_name(&p)
                .ok()
                .filter(|n| midi::wanted(n))
                .map(|n| (format!("midi:{}", midi::name(&n)), p))
        })
        .collect();
    let now: HashSet<&String> = ports.iter().map(|(id, _)| id).collect();
    for id in hub.ids(Kind::Midi).into_iter().filter(|id| !now.contains(id)) {
        if let Some(c) = open.remove(&id) {
            c.close();
        }
        hub.removed(&id);
    }
    // (let go: closed)
    for id in open.keys().filter(|id| !hub.wanted(id)).cloned().collect::<Vec<_>>() {
        if let Some(c) = open.remove(&id) {
            c.close();
            hub.opened(&id, None);
        }
    }
    for (id, port) in ports {
        if !hub.has(&id) {
            hub.added(&id, Kind::Midi, id.trim_start_matches("midi:"), None);
        }
        if open.contains_key(&id) || !hub.wanted(&id) {
            continue;
        }
        let m = midir::MidiInput::new("hl2trx").map_err(|e| e.to_string())?;
        let (h, i) = (hub.clone(), id.clone());
        match m.connect(&port, "hl2trx-in", move |_, msg, _| h.input(&i, msg), ()) {
            Ok(c) => {
                open.insert(id, c);
            }
            Err(e) => return Err(format!("{}: {e}", id.trim_start_matches("midi:"))),
        }
    }
    Ok(())
}
