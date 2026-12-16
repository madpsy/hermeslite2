//! Finding the server computer's controllers: every few seconds the E-Coder panels, Icom RC-28s and ELAD TM-2s (HID:
//! Linux hidraw, macOS IOKit, Windows) and the MIDI ports (ALSA, CoreMIDI, WinMM) there are looked for and listed; one
//! is opened only while it serves a radio, and closed when it's let go or gone (what it keyed let go): macOS gives a
//! HID device to one program and Windows a MIDI input, so a browser on this computer can have one the server doesn't
//! use. Each HID device has a reader thread of its own: its reports in,
//! the keyer polled between them, its output report written when the page applying it sends one (the latest only).
//! A MIDI input's output port of the same name, if any, takes the page's feedback. On Linux the service's user needs
//! to read and write /dev/hidraw* (the installer's udev rules for 1fc9:0003, 0c26:001e and 1721:0614) and to be in
//! the audio group for MIDI.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use tokio::sync::watch;

use super::{CtlDevs, Kind, ecoder, midi, rc28, tm2};

const SCAN: Duration = Duration::from_secs(3);

/// The HID devices looked for: kind, vendor, product, usage page (0: any), name, as ids are made ("ecoder:<serial>").
const HID: [(Kind, u16, u16, u16, &str, &str); 3] = [
    (
        Kind::Ecoder,
        ecoder::VENDOR,
        ecoder::PRODUCT,
        ecoder::USAGE_PAGE,
        "E-Coder panel",
        "ecoder",
    ),
    (Kind::Rc28, rc28::VENDOR, rc28::PRODUCT, 0, "Icom RC-28", "rc28"),
    (Kind::Tm2, tm2::VENDOR, tm2::PRODUCT, 0, "ELAD TM-2", "tm2"),
];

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
                    .and_then(|_| HID.iter().try_for_each(|&(_, v, p, ..)| api.add_devices(v, p)))
                {
                    errors.push(format!("HID: {e}"));
                } else {
                    let mut found: Vec<(String, Kind, &str, std::ffi::CString)> = vec![];
                    for d in api.device_list() {
                        let Some(&(kind, _, _, _, name, pre)) = HID.iter().find(|h| {
                            d.vendor_id() == h.1
                                && d.product_id() == h.2
                                && (d.usage_page() == 0 || h.3 == 0 || d.usage_page() == h.3)
                        }) else {
                            continue;
                        };
                        let id = match d.serial_number().map(str::trim).filter(|s| !s.is_empty()) {
                            Some(s) => format!("{pre}:{s}"),
                            None => format!("{pre}:{}", d.path().to_string_lossy()),
                        };
                        // (one of a device's several interfaces or collections)
                        if !found.iter().any(|f| f.0 == id) {
                            found.push((id, kind, name, d.path().to_owned()));
                        }
                    }
                    let now: HashSet<&String> = found.iter().map(|f| &f.0).collect();
                    for id in present.iter().filter(|id| !now.contains(id) && !open.lock().contains(*id)).cloned().collect::<Vec<_>>() {
                        present.remove(&id);
                        hub.removed(&id);
                    }
                    for (id, kind, name, path) in found {
                        if present.insert(id.clone()) {
                            hub.added(&id, kind, name, None);
                        }
                        if open.lock().contains(&id) || !hub.wanted(&id) {
                            continue;
                        }
                        match api.open_path(&path) {
                            Ok(dev) => {
                                open.lock().insert(id.clone());
                                let (hub, open, alive) = (hub.clone(), open.clone(), alive.clone());
                                let _ = std::thread::Builder::new()
                                    .name(pre_thread(kind).into())
                                    .spawn(move || {
                                        read(&hub, &id, kind, name, dev, &alive);
                                        hub.opened(&id, None);
                                        open.lock().remove(&id);
                                    });
                            }
                            Err(e) => errors.push(format!(
                                "{name} at {}: {e} (on Linux: the udev rule, install-linux.sh adds it)",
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

fn pre_thread(kind: Kind) -> &'static str {
    match kind {
        Kind::Ecoder => "e-coder",
        Kind::Rc28 => "rc-28",
        Kind::Tm2 => "tm-2",
        Kind::Midi => "midi",
    }
}

/// A HID device's reports until it goes (or the server stops: dark then). Reads time out every couple of
/// milliseconds for the keyer's timer and the output report.
fn read(hub: &CtlDevs, id: &str, kind: Kind, name: &str, dev: hidapi::HidDevice, alive: &AtomicBool) {
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    hub.opened(id, Some(tx));
    tracing::info!("{name} {id}: opened (it serves a radio)");
    let mut buf = [0u8; 64];
    // (report ID 0 first: none)
    let write = |b: &[u8]| dev.write(&[&[0u8][..], b].concat());
    let dark = kind.dark().unwrap_or_default();
    // (as its maker's software does at open: all off; the page applying it sets them. An RC-28 is asked its
    // firmware too, as its own software does.)
    let _ = write(&dark);
    if kind == Kind::Rc28 {
        let _ = write(&rc28::query());
    }
    while alive.load(Ordering::Relaxed) && hub.wanted(id) {
        match dev.read_timeout(&mut buf, 2) {
            Ok(0) => {}
            Ok(n) => hub.input(id, &buf[..n]),
            Err(e) => {
                tracing::info!("{name} {id}: {e}");
                break;
            }
        }
        hub.poll(id);
        if let Some(b) = rx.try_iter().last()
            && let Err(e) = write(&b)
        {
            tracing::info!("{name} {id}: {e}");
            break;
        }
    }
    // (a TM-2 blanked twice: its first frame after a change can be dropped)
    let _ = write(&dark);
    if kind == Kind::Tm2 {
        let _ = write(&dark);
    }
}

/// A MIDI output port's messages from the page until its device goes (the sender dropped).
fn midi_out(mut c: midir::MidiOutputConnection, rx: std::sync::mpsc::Receiver<Vec<u8>>) {
    while let Ok(b) = rx.recv() {
        for m in b.chunks(3) {
            if c.send(m).is_err() {
                break;
            }
        }
    }
    c.close();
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
    // (let go: closed, its output port too)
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
                hub.opened(&id, midi_output(&id));
                open.insert(id, c);
            }
            Err(e) => return Err(format!("{}: {e}", id.trim_start_matches("midi:"))),
        }
    }
    Ok(())
}

/// The output port of a MIDI input's name, opened, its messages through a thread of its own (None: it has none).
fn midi_output(id: &str) -> Option<std::sync::mpsc::Sender<Vec<u8>>> {
    let m = midir::MidiOutput::new("hl2trx").ok()?;
    let port = m.ports().into_iter().find(|p| {
        m.port_name(p)
            .is_ok_and(|n| midi::wanted(&n) && format!("midi:{}", midi::name(&n)) == id)
    })?;
    let c = m
        .connect(&port, "hl2trx-out")
        .map_err(|e| tracing::info!("MIDI out {id}: {e}"))
        .ok()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("midi-out".into())
        .spawn(move || midi_out(c, rx))
        .ok()?;
    Some(tx)
}
