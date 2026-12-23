//! The station's saved settings: each radio's (by MAC), the radios removed, and the remote-access password. Kept in
//! the server's database (see `db`), and set from the pages; nothing here is edited by hand.
//!
//! A config file from before the database (`config.toml` in the platform's config directory) is imported once into a
//! new database, and renamed `config.toml.imported`.

use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;
use std::path::PathBuf;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RadioConfig {
    pub mac: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<Ipv4Addr>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub receive_only: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub clock_in: hl2::clock::RefIn,
    #[serde(default, skip_serializing_if = "is_default")]
    pub clock_out: hl2::clock::RefOut,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tx: Option<engine::TxConfig>,
    /// Frequency calibration: the radio's clock fast by this many parts per billion (its tuning is corrected).
    #[serde(default, skip_serializing_if = "is_default")]
    pub freq_ppb: f64,
    /// The S-meter's trim, dB (from a signal generator's level).
    #[serde(default, skip_serializing_if = "is_default")]
    pub level_trim_db: f32,
    /// A linear amplifier after the radio: on, and its gain (dB; kept while off).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub amp_on: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub amp_gain_db: f32,
    /// Its rated output (W; 0 not given), for the meters.
    #[serde(default, skip_serializing_if = "is_default")]
    pub amp_rated_w: f32,
    /// A linear amplifier with a link: its family (`engine::amp::Kind`'s id; None with a port: "acom", as settings
    /// from before there were others), its serial port on this computer, the port's speed (0: the family's own, or
    /// found), whether its band follows the transmit frequency (None: yes), whether it's switched on with the radio
    /// taken and off when it's let go, and whether transmitting waits while it's in line on another band (None: yes).
    /// The `acom_*` names are the same settings as they were kept before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amp_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "acom_port")]
    pub amp_port: Option<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub amp_baud: u32,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "acom_follow")]
    pub amp_follow: Option<bool>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not", alias = "acom_auto_power")]
    pub amp_auto_power: bool,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "acom_guard")]
    pub amp_guard: Option<bool>,
    /// Its antenna, as the operator describes it (free text; sent with spots to PSK Reporter).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub antenna: Option<String>,
    /// The radio it's paired with for diversity, and how the two are clocked together, as the operator confirmed it
    /// (kept on both radios of the pair).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diversity: Option<DivPairing>,
    /// Its RF gain as last set (AGC, or held at a gain), applied whenever its engine starts: a radio held for
    /// receivers or diversity keeps the setting it was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rx_gain: Option<RxGainCfg>,
}

/// A radio's RF gain as kept: its AGC on, or held at `db` (the gain it had, kept with the AGC on too).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RxGainCfg {
    pub agc: bool,
    pub db: i32,
}

/// A diversity pairing as kept on one of its radios: the other's MAC and the wiring (see `Config::set_div_pair`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DivPairing {
    pub partner: String,
    pub wiring: String,
}

/// How a diversity pair is clocked together, as confirmed by the operator: "hl2:<MAC>" (that radio's CL2 into the
/// other's CL1), "gpsdo" (one reference into both radios' CL1), "gpsdo:<MAC>" (a reference into that radio, its CL2
/// into the other's CL1) or "none" (not linked: combining can't work).
pub fn div_wiring_ok(w: &str) -> bool {
    match w.split_once(':') {
        Some(("hl2" | "gpsdo", mac)) => crate::parse_mac(mac).is_some(),
        None => matches!(w, "gpsdo" | "none"),
        _ => false,
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Config {
    #[serde(default, rename = "radio")]
    pub radios: Vec<RadioConfig>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub access: AccessConfig,
    /// Radios removed (MACs): discovery no longer adds them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
    #[serde(skip)]
    db: Option<std::sync::Arc<crate::db::Db>>,
}

/// Who may use the server from elsewhere (localhost is always open).
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccessConfig {
    /// The password remote clients sign in with. Unset: remote clients may listen but never transmit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

impl std::fmt::Debug for crate::db::Db {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Db({:?})", self.path())
    }
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// Where the config file was, before the database.
pub fn legacy_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("hl2trx").join("config.toml"))
}

pub(crate) const TOKEN: &str = "access.token";
const REMOVED: &str = "radios.removed";
/// MAC address changes stored in a radio and not yet seen in use ([[from, to], ...]).
const MOVES: &str = "radios.mac_moves";

impl Config {
    /// The settings kept in `db`; a new database first takes in the old config file at `legacy` (if there is one).
    pub fn open(db: std::sync::Arc<crate::db::Db>, legacy: Option<PathBuf>) -> Config {
        if db.fresh
            && let Some(p) = legacy.filter(|p| p.exists())
        {
            Self::import(&db, &p);
        }
        let mut c = Config {
            radios: db
                .radios()
                .into_iter()
                .filter_map(|(mac, json)| {
                    serde_json::from_str::<RadioConfig>(&json)
                        .map_err(|e| tracing::error!("state, radio {mac}: {e}; its settings are not used"))
                        .ok()
                })
                .collect(),
            access: AccessConfig { token: db.setting(TOKEN) },
            removed: db.setting(REMOVED).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default(),
            db: Some(db),
        };
        for r in &mut c.radios {
            if let Some(tx) = r.tx.as_mut() {
                for w in tx.sanitize() {
                    tracing::error!("state, radio {}: {w}", r.mac);
                }
            }
        }
        tracing::info!("{} radios saved", c.radios.len());
        c
    }

    /// Not kept anywhere (tests).
    pub fn memory() -> Config {
        Config::open(std::sync::Arc::new(crate::db::Db::memory()), None)
    }

    /// The old config file into the database (and the radios' caches beside it, if they were elsewhere); the file
    /// is then renamed, so it's never read again.
    fn import(db: &std::sync::Arc<crate::db::Db>, p: &std::path::Path) {
        let text = match std::fs::read_to_string(p) {
            Ok(t) => t,
            Err(e) => return tracing::error!("{}: {e}; not imported", p.display()),
        };
        let old = match toml::from_str::<Config>(&text) {
            Ok(c) => c,
            Err(e) => return tracing::error!("{}: {e}; not imported", p.display()),
        };
        let c = Config { db: Some(db.clone()), ..old };
        c.save();
        if let (Some(from), Some(to)) = (p.parent(), db.dir())
            && from != to
            && let Ok(rd) = std::fs::read_dir(from)
        {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if (n.starts_with("clock-") && n.ends_with(".txt")) || (n.starts_with("ps-") && n.ends_with(".json")) {
                    let _ = std::fs::copy(e.path(), to.join(&n));
                }
            }
        }
        let done = p.with_extension("toml.imported");
        let _ = std::fs::rename(p, &done);
        tracing::info!("imported {} ({} radios); it is now {}", p.display(), c.radios.len(), done.display());
    }

    fn find(&self, mac: &[u8; 6]) -> Option<usize> {
        self.radios.iter().position(|r| crate::parse_mac(&r.mac).as_ref() == Some(mac))
    }

    /// Whether anything is kept for this radio (a name, a marking, a calibration, ...), used yet or not.
    pub fn knows(&self, mac: &[u8; 6]) -> bool {
        self.find(mac).is_some()
    }

    pub fn tx_config(&self, mac: &[u8; 6]) -> engine::TxConfig {
        let Some(i) = self.find(mac) else { return Default::default() };
        let r = &self.radios[i];
        // (an amplifier fitted: a gain set on, or a link)
        engine::TxConfig { amp_fitted: r.amp_on || r.amp_port.is_some(), ..r.tx.clone().unwrap_or_default() }
    }

    /// The engine's options for this radio: its clock reference, and where its clock chip's crystal settings are kept.
    pub fn engine_opts(&self, mac: &[u8; 6], base: &engine::Options) -> engine::Options {
        let mut o = base.clone();
        if let Some(i) = self.find(mac) {
            o.ref_in = self.radios[i].clock_in;
            o.ref_out = self.radios[i].clock_out;
            o.ppm = self.radios[i].freq_ppb * 1e-3;
            o.level_trim_db = self.radios[i].level_trim_db;
            if let Some(g) = self.radios[i].rx_gain {
                o.agc = g.agc;
                o.lna_db = g.db.clamp(-12, 48);
            }
        }
        o.amp = self.amp_link(mac);
        o.clock_state = self.dir().map(|d| d.join(format!("clock-{}.txt", crate::mac_string(mac).replace(':', ""))));
        o
    }

    /// A radio's clock reference (as configured).
    pub fn clock(&self, mac: &[u8; 6]) -> (hl2::clock::RefIn, hl2::clock::RefOut) {
        self.find(mac).map(|i| (self.radios[i].clock_in, self.radios[i].clock_out)).unwrap_or_default()
    }

    /// A radio's RF gain as set: kept (saved only when it changed).
    pub fn set_rx_gain(&mut self, mac: &[u8; 6], g: RxGainCfg) {
        let i = match self.find(mac) {
            Some(i) => i,
            None => {
                self.radios.push(RadioConfig { mac: crate::mac_string(mac), ..Default::default() });
                self.radios.len() - 1
            }
        };
        if self.radios[i].rx_gain != Some(g) {
            self.radios[i].rx_gain = Some(g);
            self.save();
        }
    }

    pub fn set_clock(&mut self, mac: &[u8; 6], ref_in: hl2::clock::RefIn, ref_out: hl2::clock::RefOut) {
        let i = match self.find(mac) {
            Some(i) => i,
            None => {
                self.radios.push(RadioConfig { mac: crate::mac_string(mac), ..Default::default() });
                self.radios.len() - 1
            }
        };
        self.radios[i].clock_in = ref_in;
        self.radios[i].clock_out = ref_out;
        self.save();
    }

    /// A radio's calibration: frequency (ppb) and the S-meter's trim (dB).
    /// Where the database is kept (the radios' caches go beside it).
    pub fn dir(&self) -> Option<PathBuf> {
        self.db.as_ref().and_then(|d| d.dir())
    }

    /// A radio's linear amplifier: on, its gain (dB) and its rated output (W; 0 not given).
    pub fn amp(&self, mac: &[u8; 6]) -> (bool, f32, f32) {
        self.find(mac)
            .map(|i| (self.radios[i].amp_on, self.radios[i].amp_gain_db, self.radios[i].amp_rated_w))
            .unwrap_or_default()
    }

    pub fn set_amp(&mut self, mac: &[u8; 6], on: bool, gain_db: f32, rated_w: f32) {
        let i = match self.find(mac) {
            Some(i) => i,
            None => {
                self.radios.push(RadioConfig { mac: crate::mac_string(mac), ..Default::default() });
                self.radios.len() - 1
            }
        };
        self.radios[i].amp_on = on;
        self.radios[i].amp_gain_db = gain_db;
        self.radios[i].amp_rated_w = rated_w;
        self.save();
    }

    /// A radio's amplifier link, if a port is set (and its family is one this server has).
    pub fn amp_link(&self, mac: &[u8; 6]) -> Option<engine::amp::Config> {
        let r = &self.radios[self.find(mac)?];
        let kind = match r.amp_kind.as_deref() {
            None => engine::amp::Kind::Acom,
            Some(k) => engine::amp::Kind::from_id(k)?,
        };
        Some(engine::amp::Config {
            kind,
            port: r.amp_port.clone()?,
            baud: r.amp_baud,
            follow: r.amp_follow.unwrap_or(true),
            auto_power: r.amp_auto_power,
            guard: r.amp_guard.unwrap_or(true),
        })
    }

    pub fn set_amp_link(&mut self, mac: &[u8; 6], cfg: Option<engine::amp::Config>) {
        let i = match self.find(mac) {
            Some(i) => i,
            None => {
                self.radios.push(RadioConfig { mac: crate::mac_string(mac), ..Default::default() });
                self.radios.len() - 1
            }
        };
        let r = &mut self.radios[i];
        r.amp_kind = cfg.as_ref().map(|c| c.kind.id().to_string());
        r.amp_port = cfg.as_ref().map(|c| c.port.clone());
        r.amp_baud = cfg.as_ref().map_or(0, |c| c.baud);
        r.amp_auto_power = cfg.as_ref().is_some_and(|c| c.auto_power);
        r.amp_guard = cfg.as_ref().and_then(|c| (!c.guard).then_some(false));
        r.amp_follow = cfg.filter(|c| !c.follow).map(|_| false);
        self.save();
    }

    /// A radio's antenna ("" none).
    pub fn antenna(&self, mac: &[u8; 6]) -> String {
        self.find(mac).and_then(|i| self.radios[i].antenna.clone()).unwrap_or_default()
    }

    pub fn set_antenna(&mut self, mac: &[u8; 6], antenna: Option<String>) {
        let i = match self.find(mac) {
            Some(i) => i,
            None => {
                self.radios.push(RadioConfig { mac: crate::mac_string(mac), ..Default::default() });
                self.radios.len() - 1
            }
        };
        self.radios[i].antenna = antenna;
        self.save();
    }

    pub fn calibration(&self, mac: &[u8; 6]) -> (f64, f32) {
        self.find(mac).map(|i| (self.radios[i].freq_ppb, self.radios[i].level_trim_db)).unwrap_or_default()
    }

    pub fn set_calibration(&mut self, mac: &[u8; 6], freq_ppb: f64, level_trim_db: f32) {
        let i = match self.find(mac) {
            Some(i) => i,
            None => {
                self.radios.push(RadioConfig { mac: crate::mac_string(mac), ..Default::default() });
                self.radios.len() - 1
            }
        };
        self.radios[i].freq_ppb = freq_ppb;
        self.radios[i].level_trim_db = level_trim_db;
        self.save();
    }

    /// Set a radio's filter board and OC pins (the rest of its TX config kept); the TX config now.
    pub fn set_oc(
        &mut self,
        mac: &[u8; 6],
        board: engine::FilterBoard,
        oc: engine::oc::OcConfig,
        xv: Vec<engine::oc::Transverter>,
    ) -> engine::TxConfig {
        let i = match self.find(mac) {
            Some(i) => i,
            None => {
                self.radios.push(RadioConfig { mac: crate::mac_string(mac), ..Default::default() });
                self.radios.len() - 1
            }
        };
        let tx = self.radios[i].tx.get_or_insert_with(Default::default);
        tx.filter_board = board;
        tx.oc = oc;
        tx.transverters = xv;
        self.save();
        self.tx_config(mac)
    }

    /// Set a radio's power calibration (the rest of its TX config kept); the TX config now.
    pub fn set_power_cal(
        &mut self,
        mac: &[u8; 6],
        cal: std::collections::BTreeMap<String, engine::tx::BandCal>,
    ) -> engine::TxConfig {
        let i = match self.find(mac) {
            Some(i) => i,
            None => {
                self.radios.push(RadioConfig { mac: crate::mac_string(mac), ..Default::default() });
                self.radios.len() - 1
            }
        };
        let tx = self.radios[i].tx.get_or_insert_with(Default::default);
        tx.power_cal = cal;
        self.save();
        self.tx_config(mac)
    }

    pub fn receive_only(&self, mac: &[u8; 6]) -> bool {
        self.find(mac).is_some_and(|i| self.radios[i].receive_only)
    }

    /// Mark a radio receive only (never transmit through it), or not; saved.
    pub fn set_receive_only(&mut self, mac: &[u8; 6], on: bool) {
        let i = match self.find(mac) {
            Some(i) => i,
            None => {
                self.radios.push(RadioConfig { mac: crate::mac_string(mac), ..Default::default() });
                self.radios.len() - 1
            }
        };
        self.radios[i].receive_only = on;
        self.save();
    }

    /// A radio's name (None: none), kept (adding the radio if new).
    pub fn set_name(&mut self, mac: &[u8; 6], name: Option<String>) {
        let i = match self.find(mac) {
            Some(i) => i,
            None => {
                self.radios.push(RadioConfig { mac: crate::mac_string(mac), ..Default::default() });
                self.radios.len() - 1
            }
        };
        self.radios[i].name = name;
        self.save();
    }

    /// Forget a radio's settings (its clock state too) and mark it removed.
    pub fn remove(&mut self, mac: &[u8; 6]) {
        if let Some(i) = self.find(mac) {
            self.radios.remove(i);
        }
        if let Some(p) = self.engine_opts(mac, &engine::Options::default()).clock_state {
            let _ = std::fs::remove_file(p);
        }
        if !self.is_removed(mac) {
            self.removed.push(crate::mac_string(mac));
        }
        self.save();
    }

    /// The MAC address changes a radio has been told of and hasn't been seen with yet: (from, to). Kept, so a radio
    /// that only restarts later (or while the server is down) still finds its settings.
    pub fn mac_moves(&self) -> Vec<(String, String)> {
        let kept = self.db.as_ref().and_then(|d| d.setting(MOVES));
        kept.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
    }

    /// Forget the changes that name either address; then, if `keep`, expect this one.
    pub fn set_mac_move(&self, from: &[u8; 6], to: &[u8; 6], keep: bool) {
        let Some(db) = &self.db else { return };
        let (f, t) = (crate::mac_string(from), crate::mac_string(to));
        let mut v = self.mac_moves();
        v.retain(|(a, b)| ![a, b].iter().any(|m| **m == f || **m == t));
        if keep {
            v.push((f, t));
        }
        let j = (!v.is_empty()).then(|| serde_json::to_string(&v).unwrap_or_default());
        db.set_setting(MOVES, j.as_deref());
    }

    /// A radio's MAC address is now `to`: its settings with it, its diversity pairing (its partner's and the
    /// wiring), all else the database keeps for it, and its files beside it.
    pub fn move_mac(&mut self, from: &[u8; 6], to: &[u8; 6]) {
        let (f, t) = (crate::mac_string(from), crate::mac_string(to));
        let is = |m: &str, mac: &[u8; 6]| crate::parse_mac(m).as_ref() == Some(mac);
        self.radios.retain(|r| !is(&r.mac, to));
        self.removed.retain(|m| !is(m, to));
        for r in &mut self.radios {
            if is(&r.mac, from) {
                r.mac = t.clone();
            }
            let Some(d) = &mut r.diversity else { continue };
            if is(&d.partner, from) {
                d.partner = t.clone();
            }
            if let Some((how, m)) = d.wiring.split_once(':')
                && is(m, from)
            {
                d.wiring = format!("{how}:{t}");
            }
        }
        self.save();
        if let Some(db) = &self.db {
            db.move_mac(&f, &t, &[MOVES, REMOVED, TOKEN]);
        }
        if let Some(dir) = self.dir() {
            for (what, ext) in [("clock", "txt"), ("ps", "json")] {
                let at = |m: &str| dir.join(format!("{what}-{}.{ext}", m.replace(':', "")));
                if at(&f).exists() {
                    let _ = std::fs::rename(at(&f), at(&t));
                }
            }
        }
    }

    pub fn is_removed(&self, mac: &[u8; 6]) -> bool {
        self.removed.iter().any(|m| crate::parse_mac(m).as_ref() == Some(mac))
    }

    /// A radio's limits, region and country set (the rest of its TX config kept); the TX config now.
    pub fn set_limits(&mut self, mac: &[u8; 6], f: impl FnOnce(&mut engine::TxConfig)) -> engine::TxConfig {
        let i = match self.find(mac) {
            Some(i) => i,
            None => {
                self.radios.push(RadioConfig { mac: crate::mac_string(mac), ..Default::default() });
                self.radios.len() - 1
            }
        };
        let tx = self.radios[i].tx.get_or_insert_with(Default::default);
        f(tx);
        self.save();
        self.tx_config(mac)
    }

    /// The remote-access password ("" or None: none).
    pub fn set_token(&mut self, token: Option<String>) {
        self.access.token = token.filter(|t| !t.trim().is_empty());
        self.save();
    }

    /// Save a radio's name and last address (adding it if new; no longer removed).
    pub fn remember(&mut self, mac: &[u8; 6], name: Option<String>, address: Option<Ipv4Addr>) {
        let i = match self.find(mac) {
            Some(i) => i,
            None => {
                self.radios.push(RadioConfig { mac: crate::mac_string(mac), ..Default::default() });
                self.radios.len() - 1
            }
        };
        self.removed.retain(|m| crate::parse_mac(m).as_ref() != Some(mac));
        let r = &mut self.radios[i];
        if name.is_some() {
            r.name = name;
        }
        if address.is_some() {
            r.address = address;
        }
        self.save();
    }

    /// The diversity pairs confirmed: (one radio's MAC, the other's, the wiring), each pair once.
    pub fn div_pairs(&self) -> Vec<(String, String, String)> {
        let mut out: Vec<(String, String, String)> = Vec::new();
        let norm = |m: &str| crate::parse_mac(m).map(|m| crate::mac_string(&m)).unwrap_or_else(|| m.to_string());
        for r in &self.radios {
            let Some(d) = &r.diversity else { continue };
            let (me, other) = (norm(&r.mac), norm(&d.partner));
            let (a, b) = if me <= other { (me, other) } else { (other, me) };
            if !out.iter().any(|(x, y, _)| *x == a && *y == b) {
                out.push((a, b, d.wiring.clone()));
            }
        }
        out
    }

    /// Pair two radios for diversity with this wiring (see `div_wiring_ok`), or unpair them (None). Either radio's
    /// earlier partner is unpaired.
    pub fn set_div_pair(&mut self, a: &[u8; 6], b: &[u8; 6], wiring: Option<&str>) -> Result<(), String> {
        if a == b {
            return Err("a radio can't be paired with itself".into());
        }
        if let Some(w) = wiring
            && !div_wiring_ok(w)
        {
            return Err(format!("{w:?}: hl2:<MAC>, gpsdo, gpsdo:<MAC> or none"));
        }
        let (ma, mb) = (crate::mac_string(a), crate::mac_string(b));
        // (the pair's old partners first, then the pair)
        let mut gone: Vec<String> = Vec::new();
        for m in [&ma, &mb] {
            if let Some(i) = self.find(&crate::parse_mac(m).unwrap())
                && let Some(d) = self.radios[i].diversity.take()
            {
                gone.push(d.partner);
            }
        }
        for g in gone {
            if let Some(i) = crate::parse_mac(&g).and_then(|m| self.find(&m)) {
                self.radios[i].diversity = None;
            }
        }
        if let Some(w) = wiring {
            for (me, other) in [(a, &mb), (b, &ma)] {
                let i = match self.find(me) {
                    Some(i) => i,
                    None => {
                        self.radios.push(RadioConfig { mac: crate::mac_string(me), ..Default::default() });
                        self.radios.len() - 1
                    }
                };
                self.radios[i].diversity = Some(DivPairing { partner: other.clone(), wiring: w.to_string() });
            }
        }
        self.save();
        Ok(())
    }

    fn save(&self) {
        let Some(db) = &self.db else { return };
        let rows: Vec<(String, String)> = self
            .radios
            .iter()
            .filter_map(|r| {
                serde_json::to_string(r)
                    .ok()
                    .map(|j| (crate::parse_mac(&r.mac).map(|m| crate::mac_string(&m)).unwrap_or(r.mac.clone()), j))
            })
            .collect();
        db.save_radios(&rows);
        db.set_setting(TOKEN, self.access.token.as_deref());
        let removed = (!self.removed.is_empty()).then(|| serde_json::to_string(&self.removed).unwrap_or_default());
        db.set_setting(REMOVED, removed.as_deref());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use std::sync::Arc;

    fn open(path: &std::path::Path) -> Config {
        Config::open(Arc::new(Db::open(Some(path.to_path_buf()))), None)
    }

    /// A radio's RF gain as set is kept, read back after a restart and given to its engine when it starts (held at
    /// a gain, or its AGC); a radio never set keeps the base options' gain.
    #[test]
    fn rf_gain_is_kept_and_reaches_the_engine() {
        let dir = std::env::temp_dir().join(format!("hl2trx-gain-{}", std::process::id()));
        let path = dir.join("hl2trx.db");
        let _ = std::fs::remove_dir_all(&dir);
        let mac = [0, 0x1c, 0xc0, 0xa2, 0x3f, 0x14];
        let other = [0, 0x1c, 0xc0, 0xa2, 0x3f, 0x15];
        {
            let mut c = open(&path);
            c.set_rx_gain(&mac, RxGainCfg { agc: false, db: 31 });
        }
        let base = engine::Options { agc: true, lna_db: 20, ..Default::default() };
        let c = open(&path);
        let o = c.engine_opts(&mac, &base);
        assert_eq!((o.agc, o.lna_db), (false, 31));
        let o = c.engine_opts(&other, &base);
        assert_eq!((o.agc, o.lna_db), (true, 20), "never set: the base's");
        let mut c = c;
        c.set_rx_gain(&mac, RxGainCfg { agc: true, db: 31 });
        let o = open(&path).engine_opts(&mac, &base);
        assert_eq!((o.agc, o.lna_db), (true, 31), "its AGC, starting from the gain it had");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Calibration is kept, read back, and reaches the engine's options; an uncalibrated radio keeps nothing for it.
    #[test]
    fn calibration_is_kept_and_reaches_the_engine() {
        let dir = std::env::temp_dir().join(format!("hl2trx-cal-{}", std::process::id()));
        let path = dir.join("hl2trx.db");
        let _ = std::fs::remove_dir_all(&dir);
        let mac = [0, 0x1c, 0xc0, 0xa2, 0x3f, 0x15];
        let other = [0, 0x1c, 0xc0, 0xa2, 0x3f, 0x14];
        {
            let mut c = open(&path);
            c.set_calibration(&mac, -1234.5, 2.5);
            c.set_clock(&other, Default::default(), Default::default());
        }
        let rows = Db::open(Some(path.clone())).radios();
        assert_eq!(
            rows.iter().filter(|(_, j)| j.contains("freq_ppb")).count(),
            1,
            "only the calibrated radio has it: {rows:?}"
        );
        let c = open(&path);
        assert_eq!(c.calibration(&mac), (-1234.5, 2.5));
        assert_eq!(c.calibration(&other), (0.0, 0.0));
        let o = c.engine_opts(&mac, &engine::Options::default());
        assert!((o.ppm - -1.2345).abs() < 1e-12);
        assert_eq!(o.level_trim_db, 2.5);
        assert_eq!(o.clock_state.unwrap().parent().unwrap(), dir, "the clock's cache beside the database");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A diversity pairing: kept on both radios, read back once, an earlier partner unpaired, the wiring checked.
    #[test]
    fn a_diversity_pair_is_kept_on_both_radios() {
        let dir = std::env::temp_dir().join(format!("hl2trx-divpair-{}", std::process::id()));
        let path = dir.join("hl2trx.db");
        let _ = std::fs::remove_dir_all(&dir);
        let (a, b, c) =
            ([0, 0x1c, 0xc0, 0xa2, 0x3f, 0x14], [0, 0x1c, 0xc0, 0xa2, 0x3f, 0x15], [0, 0x1c, 0xc0, 1, 2, 3]);
        let w = format!("hl2:{}", crate::mac_string(&a));
        open(&path).set_div_pair(&b, &a, Some(&w)).unwrap();
        let mut cfg = open(&path);
        assert_eq!(cfg.div_pairs(), [(crate::mac_string(&a), crate::mac_string(&b), w.clone())]);
        // Pairing A with C unpairs B.
        cfg.set_div_pair(&a, &c, Some("gpsdo")).unwrap();
        let cfg2 = open(&path);
        // (each pair listed lower MAC first)
        assert_eq!(cfg2.div_pairs(), [(crate::mac_string(&c), crate::mac_string(&a), "gpsdo".to_string())]);
        assert!(cfg2.radios.iter().find(|r| r.mac == crate::mac_string(&b)).unwrap().diversity.is_none());
        // Unpaired.
        cfg.set_div_pair(&c, &a, None).unwrap();
        assert!(open(&path).div_pairs().is_empty());
        // The wiring's spellings.
        assert!(cfg.set_div_pair(&a, &a, Some("gpsdo")).is_err());
        assert!(cfg.set_div_pair(&a, &b, Some("hl2")).is_err());
        assert!(cfg.set_div_pair(&a, &b, Some("hl2:nonsense")).is_err());
        for ok in ["none", "gpsdo", &format!("gpsdo:{}", crate::mac_string(&b))] {
            assert!(div_wiring_ok(ok), "{ok}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Receive only is kept and read back.
    #[test]
    fn receive_only_is_kept() {
        let dir = std::env::temp_dir().join(format!("hl2trx-rxonly-{}", std::process::id()));
        let path = dir.join("hl2trx.db");
        let _ = std::fs::remove_dir_all(&dir);
        let mac = [0, 0x1c, 0xc0, 0xa2, 0x3f, 0x14];
        let other = [0, 0x1c, 0xc0, 0xa2, 0x3f, 0x15];
        open(&path).set_receive_only(&mac, true);
        let mut c = open(&path);
        assert!(c.receive_only(&mac));
        assert!(!c.receive_only(&other));
        c.set_receive_only(&mac, false);
        assert!(!open(&path).receive_only(&mac));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A radio's MAC address changed: all that was kept under the old one is under the new, on disk too, and nothing
    /// of another radio's moves.
    #[test]
    fn everything_follows_a_changed_mac() {
        let dir = std::env::temp_dir().join(format!("hl2trx-movemac-{}", std::process::id()));
        let path = dir.join("hl2trx.db");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b, new) =
            ([0, 0x1c, 0xc0, 0xa2, 0x13, 0xdd], [0, 0x1c, 0xc0, 0xa2, 0x3f, 0x15], [0, 0x1c, 0xc0, 0xa2, 0x3f, 0x16]);
        let (sa, sb, sn) = (crate::mac_string(&a), crate::mac_string(&b), crate::mac_string(&new));
        let sess;
        {
            let db = Arc::new(Db::open(Some(path.clone())));
            let mut c = Config::open(db.clone(), None);
            c.set_name(&a, Some("Bench".into()));
            c.set_receive_only(&a, true);
            c.set_calibration(&a, 120.0, 1.5);
            c.set_name(&b, Some("Other".into()));
            c.set_div_pair(&a, &b, Some(&format!("gpsdo:{sa}"))).unwrap();
            c.remove(&new);
            c.set_token(Some(format!("a password with {sa} in it")));
            db.put_ps_correction(&sn, "stale", Some("0"));
            db.put_ps_correction(&sa, "20m", Some("1"));
            db.put_ps_correction(&sb, "20m", Some("2"));
            db.set_setting("cat.slots", Some(&format!("{{\"{sa}\":0,\"{sb}\":1}}")));
            db.set_setting(&format!("tci.on:{sa}"), Some("0"));
            let kv = [
                (format!("hl2trx.rxs.{sa}"), "mine".to_string()),
                (format!("hl2trx.rxs.{sb}"), "theirs".to_string()),
                ("hl2trx.lastRadio".to_string(), sa.clone()),
                ("hl2trx.x".to_string(), "left".to_string()),
            ];
            sess = db.create_session("Anna", &kv.into_iter().collect()).unwrap().id;
            std::fs::write(dir.join("clock-001cc0a213dd.txt"), "x").unwrap();
            c.set_mac_move(&a, &new, true);
            assert_eq!(c.mac_moves(), [(sa.clone(), sn.clone())]);
            c.move_mac(&a, &new);
            assert_eq!(c.mac_moves(), [(sa.clone(), sn.clone())], "left for the station to forget");
            c.set_mac_move(&a, &new, false);
            assert!(c.mac_moves().is_empty());
        }
        let db = Arc::new(Db::open(Some(path)));
        let c = Config::open(db.clone(), None);
        assert_eq!(c.radios.len(), 2);
        assert!(c.receive_only(&new) && !c.receive_only(&a) && !c.is_removed(&new));
        assert_eq!((c.calibration(&new), c.calibration(&a)), ((120.0, 1.5), (0.0, 0.0)));
        assert_eq!(c.div_pairs(), [(sb.clone(), sn.clone(), format!("gpsdo:{sn}"))]);
        assert_eq!(c.access.token, Some(format!("a password with {sa} in it")), "the password isn't touched");
        assert_eq!(db.ps_corrections(&sn), [("20m".to_string(), "1".to_string())]);
        assert_eq!(db.ps_corrections(&sb), [("20m".to_string(), "2".to_string())]);
        assert!(db.ps_corrections(&sa).is_empty());
        assert_eq!(db.setting("cat.slots"), Some(format!("{{\"{sn}\":0,\"{sb}\":1}}")));
        assert_eq!(db.setting(&format!("tci.on:{sn}")).as_deref(), Some("0"));
        assert_eq!(db.setting(&format!("tci.on:{sa}")), None);
        let kv = db.session_data(&sess).unwrap();
        assert_eq!(kv.get(&format!("hl2trx.rxs.{sn}")).map(String::as_str), Some("mine"));
        assert_eq!(kv.get(&format!("hl2trx.rxs.{sb}")).map(String::as_str), Some("theirs"));
        assert_eq!((kv.get("hl2trx.lastRadio"), kv.len()), (Some(&sn), 4));
        assert!(dir.join("clock-001cc0a23f16.txt").exists() && !dir.join("clock-001cc0a213dd.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The old config file goes into a new database once (radios, password, removed radios), and is renamed; a
    /// database that exists never reads it.
    #[test]
    fn the_old_config_file_is_imported_once() {
        let dir = std::env::temp_dir().join(format!("hl2trx-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("old")).unwrap();
        let legacy = dir.join("old").join("config.toml");
        std::fs::write(
            &legacy,
            "removed = [\"00:1c:c0:a2:3f:16\"]\n[[radio]]\nmac = \"00:1c:c0:a2:3f:14\"\nname = \"Bench\"\nreceive_only = true\n[radio.tx]\nmax_power_w = 3.0\n[access]\ntoken = \"a long passphrase\"\n",
        )
        .unwrap();
        std::fs::write(dir.join("old").join("ps-001cc0a23f14.json"), "{}").unwrap();
        let path = dir.join("new").join("hl2trx.db");
        let c = Config::open(Arc::new(Db::open(Some(path.clone()))), Some(legacy.clone()));
        let mac = [0, 0x1c, 0xc0, 0xa2, 0x3f, 0x14];
        assert_eq!(c.radios.len(), 1);
        assert_eq!(c.radios[0].name.as_deref(), Some("Bench"));
        assert!(c.receive_only(&mac));
        assert_eq!(c.tx_config(&mac).max_power_w, 3.0);
        assert_eq!(c.access.token.as_deref(), Some("a long passphrase"));
        assert!(c.is_removed(&[0, 0x1c, 0xc0, 0xa2, 0x3f, 0x16]));
        assert!(!legacy.exists() && legacy.with_extension("toml.imported").exists());
        assert!(dir.join("new").join("ps-001cc0a23f14.json").exists(), "the caches came along");
        drop(c);
        std::fs::write(&legacy, "[[radio]]\nmac = \"00:1c:c0:a2:3f:99\"\n").unwrap();
        let again = Config::open(Arc::new(Db::open(Some(path))), Some(legacy.clone()));
        assert_eq!(again.radios.len(), 1, "not imported into a database that exists");
        assert!(legacy.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
