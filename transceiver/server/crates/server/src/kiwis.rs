//! KiwiSDR (Offload) boxes for receivers: a KiwiSDR (or FlyDog SDR) running the kiwi-offload firmware
//! (https://github.com/madpsy/kiwi-offload), not its stock software. Its kbridge serves raw I/Q to one host at a time on
//! TCP 9073, with no password; kweb on 8073 is its own web page.
//!
//! Here: the saved list (everyone's on this server, in the database), an address checked before it's used (a stock
//! KiwiSDR told apart and said so), and the boxes found on this computer's own network when a page asks (never
//! continuously): its IPv4 subnets probed on kbridge's port, and mDNS (`_kiwi-offload._tcp`), a few seconds.
//!
//! Which box this server holds (for `host_is_us`) is told by the receivers' side with [`Kiwis::set_attached`], keyed
//! by [`box_key`] ("host:port" of its kbridge).

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use kiwioffload::{Address, DEFAULT_PORT, Identity, Info, Ipv4Net, WEB_PORT};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use wire::pb;

const SETTING: &str = "kiwi";
const MAX_SAVED: usize = 50;
/// How long an address has to answer each step of a check.
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
/// The network scan: this many addresses at a time, each given this long to accept.
const SCAN_CONCURRENCY: usize = 64;
const SCAN_CONNECT: Duration = Duration::from_millis(300);
/// mDNS is listened to this long.
const MDNS_SEARCH: Duration = Duration::from_secs(5);
const MDNS_SERVICE: &str = "_kiwi-offload._tcp.local.";
/// A page's refresh starts a new search at most this often; without one, a search is made when there's been none
/// for this long.
const REFRESH_MIN: Duration = Duration::from_secs(10);
const FOUND_FRESH: Duration = Duration::from_secs(60);
/// A refreshed info that differs only in its clock fields is written to the database at most this often.
const INFO_STORE_MIN_MS: i64 = 60_000;
/// Calibration and attenuator limits (the attenuator: the PE4312's 0 to 31.5 dB in 0.5 dB steps).
const CAL_MAX_DB: f32 = 40.0;
const ATTEN_MAX_DB: f32 = 31.5;

/// What hl2trx needs from a box, and the message when a stock KiwiSDR answers.
pub const STOCK_KIWISDR: &str = "This is a KiwiSDR running its stock software: hl2trx needs it to run kiwi-offload (https://github.com/madpsy/kiwi-offload)";

/// What a box said of itself, as kept (the fields pages are shown: kiwioffload's `Info` isn't serializable).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoxInfo {
    pub kbridge: String,
    pub fpga_build: String,
    /// "beaglebone" (a KiwiSDR) or "flydog" (kbridge's "rpi"); empty from an older kbridge.
    pub board: String,
    pub model: u32,
    pub ddcs: u32,
    pub narrow_ddcs: u32,
    pub host_ddcs: u32,
    pub host_ddcs_in_use: u32,
    pub web_ddcs: u32,
    pub max_slice: u32,
    pub adc_hz: f64,
    pub adc_bits: u32,
    pub ext_clock: bool,
    pub host_attached: bool,
    pub host: String,
    pub host_label: String,
    pub time_source: String,
    pub gps_state: String,
    pub gps_used: u32,
    pub gps_fixes: u32,
    pub adc_ppm: f64,
    pub attenuator: bool,
    pub attenuator_db: f32,
    pub adc_overload_per_s: f32,
    pub spi_max_bps: u64,
    pub lanes_max_bps: u64,
    pub total_max_bps: u64,
    pub standing_slices: u32,
    pub utc: f64,
}

impl From<&Info> for BoxInfo {
    fn from(i: &Info) -> BoxInfo {
        let gps = i.gps.clone().unwrap_or_default();
        let hw = i.hw.clone().unwrap_or_default();
        BoxInfo {
            kbridge: i.kbridge.clone(),
            fpga_build: i.fpga_build.clone(),
            board: if i.board == "rpi" { "flydog".into() } else { i.board.clone() },
            model: hw.model,
            ddcs: i.ddcs,
            narrow_ddcs: i.narrow_ddcs,
            host_ddcs: i.host_ddcs,
            host_ddcs_in_use: i.host_ddcs_in_use,
            web_ddcs: i.web_ddcs,
            max_slice: i.max_slice,
            adc_hz: i.adc_hz,
            adc_bits: i.adc_bits,
            ext_clock: i.ext_clock,
            host_attached: i.host_attached,
            host: i.host.clone(),
            host_label: i.host_label.clone(),
            time_source: i.time_source.clone(),
            gps_state: gps.state,
            gps_used: gps.used,
            gps_fixes: gps.fixes,
            adc_ppm: gps.adc_ppm,
            attenuator: hw.attenuator,
            attenuator_db: hw.attenuator_db as f32,
            adc_overload_per_s: hw.adc_overload_per_s as f32,
            spi_max_bps: i.spi_max_bps.max(0.0) as u64,
            lanes_max_bps: i.lanes_max_bps.max(0.0) as u64,
            total_max_bps: i.total_max_bps.max(0.0) as u64,
            standing_slices: i.standing_slices,
            utc: i.utc,
        }
    }
}

impl BoxInfo {
    pub fn pb(&self, host_is_us: bool) -> pb::KiwiInfo {
        pb::KiwiInfo {
            kbridge: self.kbridge.clone(),
            fpga_build: self.fpga_build.clone(),
            board: self.board.clone(),
            model: self.model,
            ddcs: self.ddcs,
            narrow_ddcs: self.narrow_ddcs,
            host_ddcs: self.host_ddcs,
            host_ddcs_in_use: self.host_ddcs_in_use,
            web_ddcs: self.web_ddcs,
            max_slice: self.max_slice,
            adc_hz: self.adc_hz,
            adc_bits: self.adc_bits,
            ext_clock: self.ext_clock,
            host_attached: self.host_attached,
            host: self.host.clone(),
            host_label: self.host_label.clone(),
            time_source: self.time_source.clone(),
            gps_state: self.gps_state.clone(),
            gps_used: self.gps_used,
            gps_fixes: self.gps_fixes,
            adc_ppm: self.adc_ppm,
            attenuator: self.attenuator,
            attenuator_db: self.attenuator_db,
            adc_overload_per_s: self.adc_overload_per_s,
            spi_max_bps: self.spi_max_bps,
            lanes_max_bps: self.lanes_max_bps,
            total_max_bps: self.total_max_bps,
            standing_slices: self.standing_slices,
            utc: self.utc,
            host_is_us,
        }
    }

    /// The same apart from what changes from second to second (its clock, the measured ADC clock, overloads).
    fn same_but_clock(&self, o: &BoxInfo) -> bool {
        let strip = |i: &BoxInfo| BoxInfo { utc: 0.0, adc_hz: 0.0, adc_ppm: 0.0, adc_overload_per_s: 0.0, ..i.clone() };
        strip(self) == strip(o)
    }

    /// A name from what it is ("KiwiSDR 2 at 192.168.1.40", "FlyDog SDR at kiwi.local"), when it says.
    fn default_label(&self, host: &str) -> Option<String> {
        if self.board == "flydog" {
            Some(format!("FlyDog SDR at {host}"))
        } else if self.model > 0 {
            Some(format!("KiwiSDR {} at {host}", self.model))
        } else {
            None
        }
    }
}

/// A saved box.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub id: u32,
    pub label: String,
    pub host: String,
    pub port: u16,
    pub web_port: u16,
    /// "manual" or "local" (found on this server's network).
    pub origin: String,
    /// Its mDNS name, when found that way.
    pub origin_key: String,
    pub cal_db: f32,
    pub attenuator_db: f32,
    pub attenuate_tx: bool,
    pub info: Option<BoxInfo>,
    pub info_ms: i64,
}

/// Where a receiver on a saved box connects, and how it's set up there.
#[derive(Clone, Debug, PartialEq)]
pub struct KiwiTarget {
    pub box_id: u32,
    pub label: String,
    pub host: String,
    pub port: u16,
    pub web_port: u16,
    pub cal_db: f32,
    pub attenuator_db: f32,
    pub attenuate_tx: bool,
}

/// A box found on the network.
#[derive(Clone, Debug)]
struct LocalBox {
    host: String,
    port: u16,
    web_port: u16,
    mdns: String,
    info: BoxInfo,
    /// The search that last saw it.
    search: u64,
}

#[derive(Default)]
struct Local {
    /// By [`box_key`].
    found: BTreeMap<String, LocalBox>,
    scanning: bool,
    browsing: bool,
    note: String,
    started: Option<Instant>,
    search: u64,
}

pub struct Kiwis {
    db: Arc<station::Db>,
    saved: Mutex<Vec<Saved>>,
    /// Bumped at each change of the saved list, or of which box this server holds (sessions send it again).
    saved_v: watch::Sender<u64>,
    /// The boxes this server's receivers hold now, by [`box_key`].
    attached: Mutex<HashSet<String>>,
    local: Mutex<Local>,
    /// Bumped as what's found changes (sessions that asked send it again).
    found_v: watch::Sender<u64>,
}

fn now_ms() -> i64 {
    crate::spots::now_ms()
}

/// A box's key: its kbridge's "host:port" (an IPv6 literal bracketed), as [`Kiwis::set_attached`] takes it.
pub fn box_key(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
}

/// A label as kept: trimmed, one line, at most 60 characters.
fn clean_label(s: &str) -> String {
    s.trim().chars().filter(|c| !c.is_control()).take(60).collect()
}

/// Calibration in dB: -40 to +40 (not a number: 0).
fn clamp_cal(db: f32) -> f32 {
    if db.is_finite() { db.clamp(-CAL_MAX_DB, CAL_MAX_DB) } else { 0.0 }
}

/// The attenuator in dB: 0 to 31.5 in 0.5 dB steps (not a number: 0).
fn clamp_atten(db: f32) -> f32 {
    if db.is_finite() { ((db.clamp(0.0, ATTEN_MAX_DB) * 2.0).round()) / 2.0 } else { 0.0 }
}

fn port16(p: u32) -> Result<Option<u16>, String> {
    match p {
        0 => Ok(None),
        1..=65535 => Ok(Some(p as u16)),
        _ => Err(format!("{p} is not a port")),
    }
}

impl Kiwis {
    pub fn new(db: Arc<station::Db>) -> Arc<Self> {
        let saved: Vec<Saved> = db.setting(SETTING).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
        Arc::new(Kiwis {
            db,
            saved: Mutex::new(saved),
            saved_v: watch::channel(0).0,
            attached: Mutex::default(),
            local: Mutex::default(),
            found_v: watch::channel(0).0,
        })
    }

    pub fn subscribe_saved(&self) -> watch::Receiver<u64> {
        self.saved_v.subscribe()
    }

    pub fn subscribe_found(&self) -> watch::Receiver<u64> {
        self.found_v.subscribe()
    }

    fn store(&self, list: &[Saved]) {
        self.db.set_setting(SETTING, Some(&serde_json::to_string(list).unwrap_or_default()));
        self.saved_v.send_modify(|v| *v += 1);
    }

    /// Whether this server's receivers hold the box at `key` ([`box_key`]).
    fn is_us(&self, key: &str) -> bool {
        self.attached.lock().contains(key)
    }

    /// The receivers' side says this server now holds (or no longer holds) the box at `box_key` ([`box_key`]: its
    /// kbridge's "host:port", as connected). Pages are shown it as `host_is_us` in the box's info, saved or found.
    pub fn set_attached(&self, box_key: &str, attached: bool) {
        let changed = {
            let mut a = self.attached.lock();
            if attached { a.insert(box_key.to_string()) } else { a.remove(box_key) }
        };
        if changed {
            if !attached {
                // (its info last read while this server held it: no one holds it now, as far as is known)
                for b in self.saved.lock().iter_mut().filter(|b| box_key == self::box_key(&b.host, b.port)) {
                    if let Some(i) = b.info.as_mut() {
                        i.host_attached = false;
                        i.host.clear();
                        i.host_label.clear();
                    }
                }
            }
            self.saved_v.send_modify(|v| *v += 1);
            if self.local.lock().found.contains_key(box_key) {
                self.found_v.send_modify(|v| *v += 1);
            }
        }
    }

    /// The saved list as pages see it.
    pub fn boxes(&self) -> pb::KiwiBoxes {
        let list = self.saved.lock().clone();
        pb::KiwiBoxes {
            boxes: list
                .iter()
                .map(|s| pb::KiwiBox {
                    id: s.id,
                    label: s.label.clone(),
                    host: s.host.clone(),
                    port: s.port as u32,
                    web_port: s.web_port as u32,
                    origin: s.origin.clone(),
                    origin_key: s.origin_key.clone(),
                    cal_db: s.cal_db,
                    attenuator_db: s.attenuator_db,
                    attenuate_tx: s.attenuate_tx,
                    info: s.info.as_ref().map(|i| i.pb(self.is_us(&box_key(&s.host, s.port)))),
                    info_ms: s.info_ms,
                })
                .collect(),
        }
    }

    /// Where a receiver on a saved box connects.
    pub fn target(&self, id: u32) -> Option<KiwiTarget> {
        let list = self.saved.lock();
        let s = list.iter().find(|s| s.id == id)?;
        Some(KiwiTarget {
            box_id: s.id,
            label: s.label.clone(),
            host: s.host.clone(),
            port: s.port,
            web_port: s.web_port,
            cal_db: s.cal_db,
            attenuator_db: s.attenuator_db,
            attenuate_tx: s.attenuate_tx,
        })
    }

    /// A saved box's info refreshed (a receiver on it read it again): the one with `box_id`, or (0) the one at
    /// `box_key`. Written to the database when what pages see changed, else at most once a minute.
    pub fn info_refreshed(&self, box_id: u32, box_key_: &str, info: &Info) {
        let new = BoxInfo::from(info);
        let mut list = self.saved.lock();
        let Some(s) =
            list.iter_mut().find(|s| if box_id != 0 { s.id == box_id } else { box_key(&s.host, s.port) == box_key_ })
        else {
            return;
        };
        let now = now_ms();
        let quiet = s.info.as_ref().is_some_and(|o| o.same_but_clock(&new)) && now - s.info_ms < INFO_STORE_MIN_MS;
        if quiet {
            return;
        }
        s.info = Some(new);
        s.info_ms = now;
        let l = list.clone();
        drop(list);
        self.store(&l);
    }

    /// Add or change one (blocking: its address is checked with kbridge's probe when it's new or changed). The id,
    /// and a word on it.
    pub fn save(&self, b: pb::KiwiBox) -> Result<(u32, String), String> {
        let existing = (b.id != 0).then(|| self.saved.lock().iter().find(|s| s.id == b.id).cloned()).flatten();
        if b.id != 0 && existing.is_none() {
            return Err("that box isn't saved any more".into());
        }
        let (port_in, web_in) = (port16(b.port)?, port16(b.web_port)?);
        // The address: as typed (host, host:port or its page's URL), its ports as given.
        let (host, port, web_port) = if b.host.trim().is_empty() {
            match existing.as_ref() {
                Some(e) => (e.host.clone(), port_in.unwrap_or(e.port), web_in.unwrap_or(e.web_port)),
                None => return Err("give its address".into()),
            }
        } else {
            let a = Address::parse(&b.host).map_err(|e| e.to_string())?;
            (a.host, port_in.unwrap_or(a.port), web_in.unwrap_or(a.web_port))
        };
        let key = box_key(&host, port);
        let unchanged = existing.as_ref().filter(|e| box_key(&e.host, e.port) == key);
        let info = match unchanged {
            Some(e) => match kiwioffload::probe(&host, port, PROBE_TIMEOUT) {
                Ok(i) => Some(BoxInfo::from(&i)),
                // (kept as it was when it can't be reached now: a label or setting change still goes)
                Err(_) => e.info.clone(),
            },
            None => match kiwioffload::probe(&host, port, PROBE_TIMEOUT) {
                Ok(i) => Some(BoxInfo::from(&i)),
                Err(e) => {
                    // (a stock KiwiSDR said so, rather than only that kbridge didn't answer)
                    if let Identity::KiwiSdr { .. } = kiwioffload::identify_at(&host, port, web_port, PROBE_TIMEOUT) {
                        return Err(STOCK_KIWISDR.into());
                    }
                    return Err(e.to_string());
                }
            },
        };
        let mut list = self.saved.lock();
        // (a saved one moved onto another's address: refused)
        if let Some(e) = existing.as_ref()
            && let Some(o) = list.iter().find(|s| box_key(&s.host, s.port) == key && s.id != e.id)
        {
            return Err(format!("“{}” is saved at that address already", o.label));
        }
        // (a box at this address already: that one, changed, rather than a second)
        let id = match existing
            .as_ref()
            .map(|e| e.id)
            .or_else(|| list.iter().find(|s| box_key(&s.host, s.port) == key).map(|s| s.id))
        {
            Some(id) => id,
            None => {
                if list.len() >= MAX_SAVED {
                    return Err(format!("{MAX_SAVED} saved boxes at most"));
                }
                list.iter().map(|s| s.id).max().unwrap_or(0) + 1
            }
        };
        let prev = list.iter().position(|s| s.id == id);
        let old = prev.map(|i| list[i].clone()).unwrap_or_default();
        let label = {
            let l = clean_label(&b.label);
            if !l.is_empty() {
                l
            } else if !old.label.is_empty() {
                old.label.clone()
            } else {
                clean_label(&info.as_ref().and_then(|i| i.default_label(&host)).unwrap_or_else(|| host.clone()))
            }
        };
        let origin = match b.origin.as_str() {
            "manual" | "local" => b.origin.clone(),
            _ if !old.origin.is_empty() => old.origin.clone(),
            _ => "manual".into(),
        };
        let note = match info.as_ref() {
            Some(i) if i.host_attached && !self.is_us(&key) => {
                let who = match (i.host_label.trim(), i.host.trim()) {
                    ("", "") => String::new(),
                    ("", a) => format!(": {a}"),
                    (l, "") => format!(": {l}"),
                    (l, a) => format!(": {l} ({a})"),
                };
                format!("saved; in use now by another host{who}")
            }
            _ => String::new(),
        };
        let s = Saved {
            id,
            label,
            host,
            port,
            web_port,
            origin,
            origin_key: if b.origin_key.is_empty() {
                old.origin_key.clone()
            } else {
                clean_label(&b.origin_key.chars().take(200).collect::<String>())
            },
            cal_db: clamp_cal(b.cal_db),
            attenuator_db: clamp_atten(b.attenuator_db),
            attenuate_tx: b.attenuate_tx,
            info_ms: if unchanged.is_some() && info == old.info { old.info_ms } else { now_ms() },
            info,
        };
        match prev {
            Some(i) => list[i] = s,
            None => list.push(s),
        }
        let l = list.clone();
        drop(list);
        self.store(&l);
        Ok((id, note))
    }

    pub fn delete(&self, id: u32) -> bool {
        let mut list = self.saved.lock();
        let n = list.len();
        list.retain(|s| s.id != id);
        if list.len() == n {
            return false;
        }
        let l = list.clone();
        drop(list);
        self.store(&l);
        true
    }

    /// Check an address someone typed or pasted (blocking): what answered there, or why not. `host_is_us` is never
    /// set here: [`Kiwis::probe_here`] sets it.
    pub fn probe(address: &str) -> pb::KiwiProbed {
        match Address::parse(address) {
            Ok(a) => probe_at(address, a),
            Err(e) => pb::KiwiProbed { address: address.to_string(), error: e.to_string(), ..Default::default() },
        }
    }

    /// [`Kiwis::probe`], with `host_is_us` set when this server holds the box.
    pub fn probe_here(&self, address: &str) -> pb::KiwiProbed {
        let mut r = Self::probe(address);
        if let Some(i) = r.info.as_mut() {
            i.host_is_us = self.is_us(&box_key(&r.host, r.port as u16));
        }
        r
    }

    /// What's been found on the network so far.
    pub fn found(&self) -> pb::KiwiFound {
        let l = self.local.lock();
        let attached = self.attached.lock();
        pb::KiwiFound {
            local: l
                .found
                .iter()
                .map(|(k, f)| pb::KiwiLocal {
                    host: f.host.clone(),
                    port: f.port as u32,
                    mdns: f.mdns.clone(),
                    info: Some(f.info.pb(attached.contains(k))),
                    web_port: f.web_port as u32,
                })
                .collect(),
            done: !l.scanning && !l.browsing,
            note: l.note.clone(),
        }
    }

    /// Look on this server's own network: its IPv4 subnets probed on kbridge's port and mDNS, together, a few
    /// seconds. A new search when there's been none for a minute, or on `refresh` when the last began 10 s ago or
    /// more; one at a time. What was found stays meanwhile (a box not seen again goes when the search ends). Results
    /// come as `found_v` changes.
    pub fn browse(self: &Arc<Self>, refresh: bool) {
        self.browse_in(None, DEFAULT_PORT, true, refresh);
    }

    /// [`Kiwis::browse`] in the networks given (`None`: this computer's own, [`kiwioffload::local_subnets`]) on
    /// kbridge's `port`, with or without mDNS. Whether a search was started.
    fn browse_in(self: &Arc<Self>, nets: Option<Vec<Ipv4Net>>, port: u16, mdns: bool, refresh: bool) -> bool {
        let mut l = self.local.lock();
        if l.scanning || l.browsing {
            return false;
        }
        let wait = if refresh { REFRESH_MIN } else { FOUND_FRESH };
        if l.started.is_some_and(|t| t.elapsed() < wait) {
            return false;
        }
        l.started = Some(Instant::now());
        l.search += 1;
        let search = l.search;
        let nets = nets.unwrap_or_else(kiwioffload::local_subnets);
        l.note = if nets.is_empty() {
            "no IPv4 network to search".into()
        } else {
            format!("searched {}", nets.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(", "))
        };
        l.scanning = !nets.is_empty();
        l.browsing = mdns;
        let any = l.scanning || l.browsing;
        drop(l);
        self.found_v.send_modify(|v| *v += 1);
        if !any {
            self.part_done(search, |_| {});
            return true;
        }
        if !nets.is_empty() {
            let me = self.clone();
            std::thread::spawn(move || {
                for (a, info) in kiwioffload::scan(&nets, port, SCAN_CONCURRENCY, SCAN_CONNECT) {
                    me.merge(search, &a.to_string(), port, None, None, &info);
                }
                me.part_done(search, |l| l.scanning = false);
            });
        }
        if mdns {
            let me = self.clone();
            std::thread::spawn(move || {
                let why = me.search_mdns(search);
                me.part_done(search, |l| {
                    l.browsing = false;
                    if let Some(w) = why {
                        l.note = format!("{}; no mDNS search: {w}", l.note);
                    }
                });
            });
        }
        true
    }

    /// One part of a search finished: once both have, boxes it didn't see go.
    fn part_done(&self, search: u64, f: impl FnOnce(&mut Local)) {
        let mut l = self.local.lock();
        f(&mut l);
        if !l.scanning && !l.browsing && l.search == search {
            l.found.retain(|_, b| b.search == search);
        }
        drop(l);
        self.found_v.send_modify(|v| *v += 1);
    }

    /// A box seen by a search: by the scan, or (with its name and web port) by mDNS.
    fn merge(&self, search: u64, host: &str, port: u16, mdns: Option<&str>, web_port: Option<u16>, info: &Info) {
        let key = box_key(host, port);
        let mut l = self.local.lock();
        let b = l.found.entry(key).or_insert_with(|| LocalBox {
            host: host.to_string(),
            port,
            web_port: WEB_PORT,
            mdns: String::new(),
            info: BoxInfo::default(),
            search,
        });
        b.info = BoxInfo::from(info);
        b.search = search;
        if let Some(n) = mdns {
            b.mdns = n.to_string();
        }
        if let Some(w) = web_port {
            b.web_port = w;
        }
        drop(l);
        self.found_v.send_modify(|v| *v += 1);
    }

    /// The mDNS part (`_kiwi-offload._tcp`): each box confirmed by its probe. Why it couldn't be done, if not.
    fn search_mdns(self: &Arc<Self>, search: u64) -> Option<String> {
        let daemon = match mdns_sd::ServiceDaemon::new() {
            Ok(d) => d,
            Err(e) => return Some(e.to_string()),
        };
        let rx = match daemon.browse(MDNS_SERVICE) {
            Ok(r) => r,
            Err(e) => {
                let _ = daemon.shutdown();
                return Some(e.to_string());
            }
        };
        let until = Instant::now() + MDNS_SEARCH;
        let mut seen = HashSet::new();
        let mut checks = Vec::new();
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            let Ok(ev) = rx.recv_timeout(left) else { break };
            let mdns_sd::ServiceEvent::ServiceResolved(info) = ev else { continue };
            let name = mdns_sd::instance_name_unescaped(info.get_fullname());
            if !seen.insert(name.clone()) {
                continue;
            }
            let port = match info.get_port() {
                0 => DEFAULT_PORT,
                p => p,
            };
            let web_port =
                info.get_property_val_str("kweb").and_then(|p| p.trim().parse::<u16>().ok()).filter(|&p| p > 0);
            let mut addrs: Vec<std::net::Ipv4Addr> = info.get_addresses_v4().into_iter().collect();
            addrs.sort();
            // Confirmed by its probe (the first address that answers), off the search's thread.
            let me = self.clone();
            checks.push(std::thread::spawn(move || {
                for a in addrs {
                    if let Ok(i) = kiwioffload::probe(&a.to_string(), port, PROBE_TIMEOUT) {
                        me.merge(search, &a.to_string(), port, Some(&name), Some(web_port.unwrap_or(WEB_PORT)), &i);
                        return;
                    }
                }
            }));
        }
        let _ = daemon.stop_browse(MDNS_SERVICE);
        let _ = daemon.shutdown();
        for c in checks {
            let _ = c.join();
        }
        None
    }
}

/// [`Kiwis::probe`] at a parsed address.
fn probe_at(asked: &str, a: Address) -> pb::KiwiProbed {
    let mut r = pb::KiwiProbed { address: asked.to_string(), ..Default::default() };
    match kiwioffload::identify_at(&a.host, a.port, a.web_port, PROBE_TIMEOUT) {
        Identity::KiwiOffload { info: Some(info), .. } => {
            r.host = a.host;
            r.port = a.port as u32;
            r.web_port = a.web_port as u32;
            r.info = Some(BoxInfo::from(&*info).pb(false));
        }
        Identity::KiwiOffload { info: None, .. } => {
            r.error = format!(
                "kiwi-offload's web page answers at {}, but its kbridge doesn't on port {}",
                a.web_url(),
                a.port
            );
        }
        Identity::KiwiSdr { .. } => {
            r.stock_kiwisdr = true;
            r.error = STOCK_KIWISDR.into();
        }
        Identity::Other(why) => r.error = format!("not a KiwiSDR (Offload): {why}"),
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    /// The user's box, 2026-12-19 (kbridge 5e20ee6).
    const INF: &str = r#"{"kiwi_offload":1,"kbridge":"5e20ee6","fpga":"kiwi-offload.bit","fpga_build":"2026/12/01 16:29:16","ddcs":14,"narrow_ddcs":4,"host_ddcs":13,"web_ddcs":3,"spi_max_bps":39000000,"lanes_max_bps":45000000,"total_max_bps":84000000,"snapshot_bps":2793094,"snapshot_link":"spi","adc_hz":66666368.2,"ext_clock":false,"time_frames":true,"time_source":"system clock","host_attached":false,"host":"","host_label":"","host_ddcs_in_use":0,"web_ddcs_in_use":0,"standing_slices":1,"max_slice":14,"utc":1797710131.785,"time_map_age_s":0.78,"gps":{"state":"acquiring","channels":4,"tracking":0,"used":0,"fixes":0,"last_solution_s":255,"adc_ppm":-3.478,"tuning_ppm":-3.475,"tuning_clock":"gps","pps":true,"position_known":true},"hw":{"model":2,"adc_overload_per_s":0.0,"adc_overload_total":0,"adc_overload_age_s":-1,"attenuator":true,"attenuator_db":0.0},"fpga_drops":{"spi":0,"lanes":0},"board":"beaglebone","adc_bits":14,"cores":1,"narrow_max_r":511,"max_r":256}"#;

    /// A kbridge answering its probe with `json`, for as long as the test runs.
    fn kbridge(json: &'static str) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                let mut b = [0u8; 17];
                if s.read_exact(&mut b).is_ok() && &b == b"KIWI-OFFLOAD-INF\n" {
                    let _ = s.write_all(json.as_bytes());
                    let _ = s.write_all(b"\n");
                }
            }
        });
        port
    }

    /// A web server answering paths from a table (anything else: 404).
    fn web(pages: &'static [(&'static str, u16, &'static str)]) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut line = String::new();
                if r.read_line(&mut line).is_err() {
                    continue;
                }
                loop {
                    let mut h = String::new();
                    if r.read_line(&mut h).is_err() || h == "\r\n" || h.is_empty() {
                        break;
                    }
                }
                let path = line.split(' ').nth(1).unwrap_or("/");
                let (code, body) = pages.iter().find(|p| p.0 == path).map_or((404, "not found"), |p| (p.1, p.2));
                let _ = write!(
                    s,
                    "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        port
    }

    fn closed_port() -> u16 {
        TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    const KIWID_STATUS: &str =
        "status=active\noffline=no\nname=A Kiwi\nusers=0\nusers_max=4\nsw_version=KiwiSDR_v1.812\n";
    const OTHER: &[(&str, u16, &str)] = &[("/", 200, "<html><title>OpenWebRX</title></html>"), ("/status", 200, "ok")];

    fn new_box(host: String) -> pb::KiwiBox {
        pb::KiwiBox { host, ..Default::default() }
    }

    #[test]
    fn saved_list_round_trips_through_the_database() {
        let db = Arc::new(station::Db::memory());
        let k = Kiwis::new(db.clone());
        let port = kbridge(INF);
        let mut rx = k.subscribe_saved();
        let b = pb::KiwiBox {
            host: format!("127.0.0.1:{port}"),
            label: "Garden".into(),
            cal_db: -1.5,
            attenuator_db: 10.0,
            attenuate_tx: true,
            origin: "local".into(),
            origin_key: "kiwi-offload on kiwi".into(),
            ..Default::default()
        };
        let (id, note) = k.save(b).unwrap();
        assert_eq!((id, note.as_str()), (1, ""));
        assert!(rx.has_changed().unwrap());
        rx.mark_unchanged();
        // back on a restart
        let k2 = Kiwis::new(db);
        let t = k2.target(id).unwrap();
        assert_eq!(
            t,
            KiwiTarget {
                box_id: 1,
                label: "Garden".into(),
                host: "127.0.0.1".into(),
                port,
                web_port: WEB_PORT,
                cal_db: -1.5,
                attenuator_db: 10.0,
                attenuate_tx: true,
            }
        );
        let bx = k2.boxes();
        assert_eq!(bx.boxes.len(), 1);
        let s = &bx.boxes[0];
        assert_eq!((s.origin.as_str(), s.origin_key.as_str()), ("local", "kiwi-offload on kiwi"));
        assert_eq!(s.info.as_ref().unwrap().kbridge, "5e20ee6");
        assert!(s.info_ms > 0);
        assert!(k2.target(2).is_none());
        assert!(k2.delete(1) && !k2.delete(1) && k2.boxes().boxes.is_empty());
        assert!(Kiwis::new(k2.db.clone()).boxes().boxes.is_empty());
    }

    #[test]
    fn save_checks_and_clamps() {
        let k = Kiwis::new(Arc::new(station::Db::memory()));
        let port = kbridge(INF);
        let addr = format!("127.0.0.1:{port}");
        // the default label from what it is; values clamped
        let (id, _) = k.save(pb::KiwiBox { cal_db: 99.0, attenuator_db: 40.0, ..new_box(addr.clone()) }).unwrap();
        let s = k.saved.lock()[0].clone();
        assert_eq!(s.label, "KiwiSDR 2 at 127.0.0.1");
        assert_eq!((s.cal_db, s.attenuator_db, s.origin.as_str()), (40.0, 31.5, "manual"));
        // the same address again: that one changed, not a second
        let (id2, _) = k
            .save(pb::KiwiBox {
                cal_db: -99.0,
                attenuator_db: 10.3,
                label: "  Roof\n kiwi  ".into(),
                origin: "nonsense".into(),
                ..new_box(format!("127.0.0.1:{port}"))
            })
            .unwrap();
        assert_eq!(id2, id);
        let s = k.saved.lock()[0].clone();
        assert_eq!(k.saved.lock().len(), 1);
        assert_eq!((s.label.as_str(), s.cal_db, s.attenuator_db), ("Roof kiwi", -40.0, 10.5));
        assert_eq!(s.origin, "manual");
        // by id: settings changed, the address kept (empty), the label kept (empty)
        k.save(pb::KiwiBox { id, cal_db: f32::NAN, attenuator_db: -3.0, attenuate_tx: true, ..Default::default() })
            .unwrap();
        let s = k.saved.lock()[0].clone();
        assert_eq!((s.label.as_str(), s.cal_db, s.attenuator_db, s.attenuate_tx), ("Roof kiwi", 0.0, 0.0, true));
        assert_eq!((s.host.as_str(), s.port), ("127.0.0.1", port));
        // refusals
        assert_eq!(
            k.save(pb::KiwiBox { id: 9, ..new_box(addr.clone()) }).unwrap_err(),
            "that box isn't saved any more"
        );
        assert_eq!(k.save(new_box("  ".into())).unwrap_err(), "give its address");
        assert!(k.save(new_box("ftp://x.org".into())).is_err());
        assert_eq!(k.save(pb::KiwiBox { port: 70000, ..new_box(addr.clone()) }).unwrap_err(), "70000 is not a port");
        assert!(k.save(new_box(format!("127.0.0.1:{}", closed_port()))).is_err());
        // a stock KiwiSDR: said so
        let w = web(&[("/status", 200, KIWID_STATUS)]);
        let e =
            k.save(pb::KiwiBox { web_port: w as u32, ..new_box(format!("127.0.0.1:{}", closed_port())) }).unwrap_err();
        assert_eq!(e, STOCK_KIWISDR);
        assert_eq!(k.saved.lock().len(), 1);
        // at most 50
        {
            let mut l = k.saved.lock();
            for i in 2..=MAX_SAVED as u32 {
                l.push(Saved { id: i, host: format!("192.0.2.{i}"), port: 9073, ..Default::default() });
            }
        }
        let p2 = kbridge(INF);
        assert_eq!(k.save(new_box(format!("127.0.0.1:{p2}"))).unwrap_err(), "50 saved boxes at most");
        // another box moved onto a saved one's address: refused
        k.saved.lock().truncate(1);
        let (other, _) = k.save(new_box(format!("127.0.0.1:{p2}"))).unwrap();
        assert_eq!(other, 2);
        let e = k.save(pb::KiwiBox { id: other, ..new_box(addr) }).unwrap_err();
        assert_eq!(e, "“Roof kiwi” is saved at that address already");
    }

    #[test]
    fn saving_one_in_use_says_by_whom() {
        const BUSY: &str = r#"{"kiwi_offload":1,"host_attached":true,"host":"10.0.0.2:4000","host_label":"krec"}"#;
        let k = Kiwis::new(Arc::new(station::Db::memory()));
        let port = kbridge(BUSY);
        let (_, note) = k.save(new_box(format!("127.0.0.1:{port}"))).unwrap();
        assert_eq!(note, "saved; in use now by another host: krec (10.0.0.2:4000)");
        // (no model or board: the host)
        assert_eq!(k.saved.lock()[0].label, "127.0.0.1");
        // ours: no word
        k.set_attached(&box_key("127.0.0.1", port), true);
        let (_, note) = k.save(new_box(format!("127.0.0.1:{port}"))).unwrap();
        assert_eq!(note, "");
    }

    #[test]
    fn probes() {
        // kiwi-offload
        let port = kbridge(INF);
        let r = probe_at("x", Address { host: "127.0.0.1".into(), port, web_port: closed_port() });
        assert_eq!(r.error, "");
        assert_eq!((r.address.as_str(), r.host.as_str(), r.port), ("x", "127.0.0.1", port as u32));
        assert!(!r.stock_kiwisdr);
        assert_eq!(r.info.as_ref().unwrap().model, 2);
        let r = Kiwis::probe(&format!("127.0.0.1:{port}"));
        assert_eq!((r.host.as_str(), r.port, r.web_port), ("127.0.0.1", port as u32, WEB_PORT as u32));
        let k = Kiwis::new(Arc::new(station::Db::memory()));
        k.set_attached(&box_key("127.0.0.1", port), true);
        assert!(k.probe_here(&format!("127.0.0.1:{port}")).info.unwrap().host_is_us);
        // a stock KiwiSDR
        let w = web(&[("/status", 200, KIWID_STATUS)]);
        let r = probe_at("s", Address { host: "127.0.0.1".into(), port: closed_port(), web_port: w });
        assert!(r.stock_kiwisdr);
        assert_eq!(r.error, STOCK_KIWISDR);
        assert!(r.error.contains("https://github.com/madpsy/kiwi-offload"));
        assert!(r.host.is_empty() && r.info.is_none());
        // something else
        let w = web(OTHER);
        let r = probe_at("o", Address { host: "127.0.0.1".into(), port: closed_port(), web_port: w });
        assert!(!r.stock_kiwisdr);
        assert!(r.error.starts_with("not a KiwiSDR (Offload): no kbridge on"), "{}", r.error);
        // kweb without kbridge
        const KWEB: &[(&str, u16, &str)] = &[("/", 200, "<html><head><title>kweb</title></head></html>")];
        let w = web(KWEB);
        let cp = closed_port();
        let r = probe_at("k", Address { host: "127.0.0.1".into(), port: cp, web_port: w });
        assert_eq!(
            r.error,
            format!("kiwi-offload's web page answers at http://127.0.0.1:{w}/, but its kbridge doesn't on port {cp}")
        );
        // a bad address
        let r = Kiwis::probe("ftp://x.org");
        assert_eq!((r.address.as_str(), r.error.as_str()), ("ftp://x.org", "ftp addresses are not receivers"));
        assert_eq!(Kiwis::probe("  ").error, "no address entered");
    }

    #[test]
    fn every_info_field_mapped() {
        let i = BoxInfo::from(&Info::parse(INF.as_bytes()).unwrap());
        let p = i.pb(false);
        let want = pb::KiwiInfo {
            kbridge: "5e20ee6".into(),
            fpga_build: "2026/12/01 16:29:16".into(),
            board: "beaglebone".into(),
            model: 2,
            ddcs: 14,
            narrow_ddcs: 4,
            host_ddcs: 13,
            host_ddcs_in_use: 0,
            web_ddcs: 3,
            max_slice: 14,
            adc_hz: 66666368.2,
            adc_bits: 14,
            ext_clock: false,
            host_attached: false,
            host: String::new(),
            host_label: String::new(),
            time_source: "system clock".into(),
            gps_state: "acquiring".into(),
            gps_used: 0,
            gps_fixes: 0,
            adc_ppm: -3.478,
            attenuator: true,
            attenuator_db: 0.0,
            adc_overload_per_s: 0.0,
            spi_max_bps: 39_000_000,
            lanes_max_bps: 45_000_000,
            total_max_bps: 84_000_000,
            standing_slices: 1,
            utc: 1797710131.785,
            host_is_us: false,
        };
        assert_eq!(p, want);
        // the rest, with values that tell them apart
        let j = br#"{"kiwi_offload":1,"board":"rpi","ext_clock":true,"host_attached":true,"host":"10.0.0.2:4000",
            "host_label":"hl2trx","host_ddcs_in_use":5,"gps":{"state":"fix","used":6,"fixes":77},
            "hw":{"model":1,"attenuator":false,"attenuator_db":12.5,"adc_overload_per_s":3.5}}"#;
        let p = BoxInfo::from(&Info::parse(j).unwrap()).pb(true);
        assert_eq!((p.board.as_str(), p.ext_clock, p.host_attached), ("flydog", true, true));
        assert_eq!((p.host.as_str(), p.host_label.as_str(), p.host_ddcs_in_use), ("10.0.0.2:4000", "hl2trx", 5));
        assert_eq!((p.gps_state.as_str(), p.gps_used, p.gps_fixes), ("fix", 6, 77));
        assert_eq!((p.model, p.attenuator, p.attenuator_db, p.adc_overload_per_s), (1, false, 12.5, 3.5));
        assert!(p.host_is_us);
        // no gps or hw: zeros
        let p = BoxInfo::from(&Info::parse(br#"{"kiwi_offload":1,"gps":null,"hw":null}"#).unwrap()).pb(false);
        assert_eq!((p.gps_state.as_str(), p.model, p.attenuator), ("", 0, false));
        // labels from it
        assert_eq!(i.default_label("k.local").unwrap(), "KiwiSDR 2 at k.local");
        assert_eq!(BoxInfo { board: "flydog".into(), ..i.clone() }.default_label("f").unwrap(), "FlyDog SDR at f");
        assert_eq!(BoxInfo::default().default_label("h"), None);
    }

    #[test]
    fn host_is_us_follows_set_attached() {
        let k = Kiwis::new(Arc::new(station::Db::memory()));
        let i = BoxInfo::from(&Info::parse(INF.as_bytes()).unwrap());
        let s = Saved { id: 1, host: "192.0.2.5".into(), port: 9073, info: Some(i), ..Default::default() };
        k.saved.lock().push(s);
        let us = |k: &Kiwis| k.boxes().boxes[0].info.as_ref().unwrap().host_is_us;
        assert!(!us(&k));
        let mut rx = k.subscribe_saved();
        k.set_attached("192.0.2.5:9073", true);
        assert!(us(&k) && rx.has_changed().unwrap());
        rx.mark_unchanged();
        k.set_attached("192.0.2.5:9073", true);
        assert!(!rx.has_changed().unwrap()); // (no change, no word)
        k.set_attached("192.0.2.6:9073", true);
        assert!(us(&k));
        // (its info read while we held it: let go, it's shown free, not as held by us)
        if let Some(i) = k.saved.lock()[0].info.as_mut() {
            (i.host_attached, i.host, i.host_label) = (true, "192.0.2.1:50000".into(), "hl2trx".into());
        }
        k.set_attached("192.0.2.5:9073", false);
        assert!(!us(&k));
        let i = k.boxes().boxes[0].info.clone().unwrap();
        assert!(!i.host_attached && i.host.is_empty() && i.host_label.is_empty());
        assert_eq!(box_key("2001:db8::1", 9073), "[2001:db8::1]:9073");
        assert_eq!(box_key("k.local", 9073), "k.local:9073");
    }

    #[test]
    fn info_refreshed_updates_a_saved_box() {
        let db = Arc::new(station::Db::memory());
        let k = Kiwis::new(db.clone());
        let mut i = Info::parse(INF.as_bytes()).unwrap();
        k.saved.lock().push(Saved { id: 4, host: "192.0.2.5".into(), port: 9073, ..Default::default() });
        k.info_refreshed(4, "", &i);
        assert_eq!(k.saved.lock()[0].info.as_ref().unwrap().kbridge, "5e20ee6");
        assert!(Kiwis::new(db.clone()).saved.lock()[0].info.is_some());
        // only the clock moved: not written again within the minute
        let rx = k.subscribe_saved();
        i.utc += 5.0;
        k.info_refreshed(4, "", &i);
        assert!(!rx.has_changed().unwrap());
        // something pages see: written, by its key
        i.host_attached = true;
        k.info_refreshed(0, "192.0.2.5:9073", &i);
        assert!(rx.has_changed().unwrap());
        assert!(Kiwis::new(db).saved.lock()[0].info.as_ref().unwrap().host_attached);
        // one not saved: nothing
        k.info_refreshed(0, "192.0.2.9:9073", &i);
        k.info_refreshed(9, "", &i);
        assert_eq!(k.saved.lock().len(), 1);
    }

    fn wait_done(k: &Kiwis) -> pb::KiwiFound {
        let t = Instant::now();
        loop {
            let f = k.found();
            if f.done {
                return f;
            }
            assert!(t.elapsed() < Duration::from_secs(20), "the search didn't finish");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn browse_finds_a_box_on_the_network() {
        let k = Kiwis::new(Arc::new(station::Db::memory()));
        let port = kbridge(INF);
        let nets = vec![Ipv4Net::parse("127.0.0.1/32").unwrap(), Ipv4Net::parse("127.0.0.2/32").unwrap()];
        assert!(k.browse_in(Some(nets.clone()), port, false, false));
        // one at a time
        assert!(!k.browse_in(Some(nets.clone()), port, false, true));
        let f = wait_done(&k);
        assert_eq!(f.note, "searched 127.0.0.1/32, 127.0.0.2/32");
        assert_eq!(f.local.len(), 1);
        let l = &f.local[0];
        assert_eq!((l.host.as_str(), l.port, l.web_port, l.mdns.as_str()), ("127.0.0.1", port as u32, 8073, ""));
        assert_eq!(l.info.as_ref().unwrap().kbridge, "5e20ee6");
        assert!(!l.info.as_ref().unwrap().host_is_us);
        k.set_attached(&box_key("127.0.0.1", port), true);
        assert!(k.found().local[0].info.as_ref().unwrap().host_is_us);
        // a refresh within 10 s, or a look within the minute: no new search
        assert!(!k.browse_in(Some(nets.clone()), port, false, true));
        assert!(!k.browse_in(Some(nets.clone()), port, false, false));
        // a refresh after 10 s: searched again, the box that's gone dropped
        k.local.lock().started = Some(Instant::now() - REFRESH_MIN);
        assert!(k.browse_in(Some(nets), closed_port(), false, true));
        assert!(wait_done(&k).local.is_empty());
        // nowhere to search
        k.local.lock().started = None;
        assert!(k.browse_in(Some(Vec::new()), port, false, false));
        let f = wait_done(&k);
        assert_eq!((f.note.as_str(), f.local.len()), ("no IPv4 network to search", 0));
    }

    #[test]
    fn mdns_finds_merge_with_the_scan() {
        let k = Kiwis::new(Arc::new(station::Db::memory()));
        let i = Info::parse(INF.as_bytes()).unwrap();
        k.merge(1, "192.0.2.7", 9073, None, None, &i);
        k.merge(1, "192.0.2.7", 9073, Some("kiwi-offload on kiwi"), Some(8080), &i);
        k.merge(1, "192.0.2.7", 9073, None, None, &i);
        let f = k.found();
        assert_eq!(f.local.len(), 1);
        assert_eq!((f.local[0].mdns.as_str(), f.local[0].web_port), ("kiwi-offload on kiwi", 8080));
    }

    #[test]
    fn labels_and_clamps() {
        assert_eq!(clean_label("  a\nb  "), "ab");
        assert_eq!(clean_label(&"x".repeat(100)).len(), 60);
        assert_eq!((clamp_cal(12.25), clamp_cal(f32::INFINITY)), (12.25, 0.0));
        assert_eq!((clamp_atten(0.2), clamp_atten(0.3), clamp_atten(31.4)), (0.0, 0.5, 31.5));
    }
}
