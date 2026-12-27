//! UberSDR instances for receivers: the saved list (everyone's on this server, in the database; a password kept
//! here, never sent to a page, only to its instance), an address checked before it's used, and the instances found
//! on this computer's network (mDNS, `_ubersdr._tcp`) and in UberSDR's public list (fetched when a page asks, kept
//! 10 minutes; no position is sent with the request: distances are worked out in the page, from its locator).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use wire::pb;

const SETTING: &str = "ubersdr";
/// The public list is fetched again after this long (sooner on a page's word: at most once a minute).
const PUBLIC_FRESH: Duration = Duration::from_secs(600);
const PUBLIC_REFRESH_MIN: Duration = Duration::from_secs(60);
/// A network search lasts this long.
const LOCAL_SEARCH: Duration = Duration::from_secs(5);
const MAX_SAVED: usize = 200;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub id: u32,
    pub label: String,
    pub url: String,
    pub origin: String,
    pub origin_key: String,
    pub password: Option<String>,
    pub description: Option<ubersdr::Description>,
    pub described_ms: i64,
}

#[derive(Default)]
struct Public {
    list: Vec<pb::UbersdrPublic>,
    fetched: Option<Instant>,
    fetched_ms: i64,
    error: String,
    fetching: bool,
}

#[derive(Default)]
struct Local {
    found: BTreeMap<String, pb::UbersdrLocal>,
    searching: bool,
}

/// A pass from an instance's human check: good until then.
#[derive(Clone, Serialize, Deserialize)]
struct HumanPass {
    pass: String,
    until_ms: i64,
}
/// By saved session, then by the instance's address.
type HumanPasses = BTreeMap<String, BTreeMap<String, HumanPass>>;

/// A saved session's passes: the person who did the check has theirs, nobody else's.
struct SessionPasses {
    all: Arc<Ubersdr>,
    session: String,
}

impl engine::remote::Passes for SessionPasses {
    fn get(&self, base: &str) -> Option<String> {
        self.all.pass(&self.session, base, now_ms())
    }
    fn keep(&self, base: &str, pass: &str, expires_in_s: u32) {
        self.all.keep_pass(&self.session, base, pass, now_ms() + expires_in_s as i64 * 1000);
    }
}

pub struct Ubersdr {
    db: Arc<station::Db>,
    /// Never sent to a page.
    passes: Mutex<HumanPasses>,
    saved: Mutex<Vec<Saved>>,
    /// Bumped at each change of the saved list (sessions send it again).
    saved_v: watch::Sender<u64>,
    public: Mutex<Public>,
    local: Mutex<Local>,
    /// Bumped as what's found changes (sessions that asked send it again).
    found_v: watch::Sender<u64>,
}

fn now_ms() -> i64 {
    crate::spots::now_ms()
}

pub fn description_pb(d: &ubersdr::Description) -> pb::UbersdrDescription {
    pb::UbersdrDescription {
        name: d.name.clone(),
        callsign: d.callsign.clone(),
        location: d.location.clone(),
        antenna: d.antenna.clone(),
        lat: d.lat,
        lon: d.lon,
        maidenhead: d.maidenhead.clone(),
        gps: d.gps,
        min_hz: d.min_hz,
        max_hz: d.max_hz,
        max_clients: d.max_clients,
        available_clients: d.available_clients,
        password_only: d.password_only,
        max_session_time_s: d.max_session_time_s,
        default_frequency_hz: d.default_frequency_hz,
        default_mode: d.default_mode.clone(),
        version: d.version.clone(),
        public_iq_modes: d.public_iq_modes.clone(),
        human_check: d.human_check,
    }
}

/// Bands the list reports that the picker doesn't show (below 160 m: few listen there, and they crowd the row).
const UNSHOWN_BANDS: [&str; 2] = ["2200m", "630m"];

fn public_pb(p: &ubersdr::PublicInstance) -> pb::UbersdrPublic {
    // (the list's SNR and band conditions only while they're fresh, as its own page has them: stale ones sort last)
    let fresh = p.conditions_fresh(now_ms());
    pb::UbersdrPublic {
        id: p.id.clone(),
        name: p.name.clone(),
        callsign: p.callsign.clone(),
        location: p.location.clone(),
        country: p.country.clone(),
        country_code: p.country_code.clone(),
        lat: p.lat,
        lon: p.lon,
        maidenhead: p.maidenhead.clone(),
        url: p.url.clone(),
        max_clients: p.max_clients,
        available_clients: p.available_clients,
        max_session_time_s: p.max_session_time_s,
        public_iq_modes: p.public_iq_modes.clone(),
        snr_db: p.avg_band_snr_db.filter(|_| fresh),
        gps: p.gps,
        gpsdo: p.gpsdo,
        min_hz: p.min_hz,
        max_hz: p.max_hz,
        daylight: p.is_daylight,
        password_only: p.password_only,
        human_check: p.human_check,
        version: p.version.clone(),
        dsp: p.dsp_enabled,
        cw_skimmer: p.cw_skimmer,
        digital: p.digital_decodes,
        antenna: p.antenna_connected,
        distance_km: p.distance_km,
        bearing_deg: p.bearing_deg,
        last_report_s: p.last_report_age_s.unwrap_or(0).min(u32::MAX as u64) as u32,
        bands: if fresh {
            p.band_conditions
                .iter()
                .filter(|(b, _)| !UNSHOWN_BANDS.contains(&b.as_str()))
                .map(|(b, snr)| pb::UbersdrBand {
                    band: b.clone(),
                    quality: ubersdr::band_quality(*snr).unwrap_or("").to_string(),
                })
                .collect()
        } else {
            Vec::new()
        },
    }
}

/// A label as kept: trimmed, one line, at most 60 characters.
fn clean_label(s: &str) -> String {
    s.trim().chars().filter(|c| !c.is_control()).take(60).collect()
}

impl Ubersdr {
    pub fn new(db: Arc<station::Db>) -> Arc<Self> {
        let saved: Vec<Saved> = db.setting(SETTING).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
        let passes: HumanPasses =
            db.setting(station::HUMAN_PASSES).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
        Arc::new(Ubersdr {
            db,
            passes: Mutex::new(passes),
            saved: Mutex::new(saved),
            saved_v: watch::channel(0).0,
            public: Mutex::default(),
            local: Mutex::default(),
            found_v: watch::channel(0).0,
        })
    }

    /// Where a saved session's receivers keep their passes.
    pub fn passes(self: &Arc<Self>, session: &str) -> Arc<dyn engine::remote::Passes> {
        Arc::new(SessionPasses { all: self.clone(), session: session.to_string() })
    }

    fn pass(&self, session: &str, base: &str, now: i64) -> Option<String> {
        let all = self.passes.lock();
        all.get(session)?.get(base).filter(|p| p.until_ms > now).map(|p| p.pass.clone())
    }

    fn keep_pass(&self, session: &str, base: &str, pass: &str, until_ms: i64) {
        let mut all = self.passes.lock();
        all.entry(session.to_string()).or_default().insert(base.to_string(), HumanPass { pass: pass.into(), until_ms });
        // (those run out, and those of sessions deleted since, go)
        let now = now_ms();
        all.retain(|s, m| {
            m.retain(|_, p| p.until_ms > now);
            !m.is_empty() && self.db.session(s).is_some()
        });
        self.db.set_setting(station::HUMAN_PASSES, Some(&serde_json::to_string(&*all).unwrap_or_default()));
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

    /// The saved list as pages see it (passwords: only whether one is set).
    pub fn instances(&self) -> pb::UbersdrInstances {
        let list = self.saved.lock();
        pb::UbersdrInstances {
            instances: list
                .iter()
                .map(|s| pb::UbersdrInstance {
                    id: s.id,
                    label: s.label.clone(),
                    url: s.url.clone(),
                    origin: s.origin.clone(),
                    origin_key: s.origin_key.clone(),
                    password_set: s.password.is_some(),
                    description: s.description.as_ref().map(description_pb),
                    described_ms: s.described_ms,
                })
                .collect(),
        }
    }

    /// Where a receiver on a saved instance connects, its password with it.
    pub fn target(&self, id: u32) -> Option<engine::remote::UbersdrTarget> {
        let list = self.saved.lock();
        let s = list.iter().find(|s| s.id == id)?;
        Some(engine::remote::UbersdrTarget {
            instance_id: s.id,
            label: s.label.clone(),
            url: s.url.clone(),
            password: s.password.clone(),
        })
    }

    /// A saved instance's description refreshed (a receiver connected to it read it again).
    pub fn described(&self, id: u32, d: &ubersdr::Description) {
        let mut list = self.saved.lock();
        if let Some(s) = list.iter_mut().find(|s| s.id == id)
            && s.description.as_ref() != Some(d)
        {
            s.description = Some(d.clone());
            s.described_ms = now_ms();
            let l = list.clone();
            drop(list);
            self.store(&l);
        }
    }

    /// Add or change one (blocking: its address is checked, a password tried). The id, and a word on the password.
    pub fn save(
        &self,
        inst: pb::UbersdrInstance,
        password: Option<String>,
        clear_password: bool,
    ) -> Result<(u32, String), String> {
        let existing = (inst.id != 0).then(|| self.saved.lock().iter().find(|s| s.id == inst.id).cloned()).flatten();
        if inst.id != 0 && existing.is_none() {
            return Err("that instance isn't saved any more".into());
        }
        let password = password.map(|p| p.trim().to_string()).filter(|p| !p.is_empty());
        if password.as_ref().is_some_and(|p| p.len() > 200) {
            return Err("that password is too long".into());
        }
        // The address: checked (and its description fetched) when it's new or changed.
        let address = if inst.url.trim().is_empty() {
            existing.as_ref().map(|e| e.url.clone()).unwrap_or_default()
        } else {
            inst.url.trim().to_string()
        };
        if address.is_empty() {
            return Err("give its address".into());
        }
        let (url, desc) = match existing.as_ref().filter(|e| e.url == address) {
            Some(e) => match ubersdr::describe(&e.url) {
                Ok(d) => (e.url.clone(), Some(d)),
                // (kept as it was when it can't be reached now: a label or password change still goes)
                Err(_) => (e.url.clone(), e.description.clone()),
            },
            None => {
                let (u, d) = ubersdr::probe(&address).map_err(|e| e.to_string())?;
                (u, Some(d))
            }
        };
        let mut note = String::new();
        if let Some(p) = password.as_deref() {
            match ubersdr::admit(&url, &ubersdr::new_session_id(), Some(p)) {
                Ok(a) if a.bypassed => {
                    // (one that lets this server's address in without limits says so whatever the password, when it
                    // has none set to check it against: said, and kept, as it does no harm)
                    let anyway = ubersdr::admit(&url, &ubersdr::new_session_id(), None).is_ok_and(|b| b.bypassed);
                    note = if anyway {
                        "kept, though the receiver lets this server in without limits anyway, so it can't be told whether it's right".into()
                    } else {
                        "password accepted".into()
                    };
                }
                // (an instance with no password set takes any, checked against nothing: not one to keep)
                Ok(a) if a.allowed => {
                    return Err(
                        "the receiver let us in without taking it as a password (it may have none set): nothing saved"
                            .into(),
                    );
                }
                Ok(a) => {
                    return Err(if a.reason.is_empty() {
                        "the receiver refused the password".into()
                    } else {
                        a.reason
                    });
                }
                Err(ubersdr::Error::BadPassword) => return Err("the receiver says that password is wrong".into()),
                Err(e) => return Err(format!("the password couldn't be tried: {e}")),
            }
        }
        let mut list = self.saved.lock();
        // (another instance at this address already: that one, changed, rather than a second)
        let id = match existing.as_ref().map(|e| e.id).or_else(|| list.iter().find(|s| s.url == url).map(|s| s.id)) {
            Some(id) => id,
            None => {
                if list.len() >= MAX_SAVED {
                    return Err(format!("{MAX_SAVED} saved instances at most"));
                }
                list.iter().map(|s| s.id).max().unwrap_or(0) + 1
            }
        };
        let label = {
            let l = clean_label(&inst.label);
            if !l.is_empty() {
                l
            } else if let Some(e) = list.iter().find(|s| s.id == id) {
                e.label.clone()
            } else {
                desc.as_ref()
                    .map(|d| if d.name.is_empty() { d.callsign.clone() } else { d.name.clone() })
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| url.clone())
            }
        };
        let prev = list.iter().position(|s| s.id == id);
        let old = prev.map(|i| list[i].clone()).unwrap_or_default();
        let s = Saved {
            id,
            label: clean_label(&label),
            url,
            origin: if inst.origin.is_empty() {
                if old.origin.is_empty() { "manual".into() } else { old.origin.clone() }
            } else {
                inst.origin.chars().take(16).collect()
            },
            origin_key: if inst.origin_key.is_empty() {
                old.origin_key.clone()
            } else {
                inst.origin_key.chars().take(200).collect()
            },
            password: if clear_password { None } else { password.or(old.password.clone()) },
            described_ms: if desc.is_some() { now_ms() } else { old.described_ms },
            description: desc,
        };
        match prev {
            Some(i) => list[i] = s,
            None => list.push(s),
        }
        let l = list.clone();
        drop(list);
        self.store(&l);
        if clear_password && note.is_empty() {
            note = "password removed".into();
        }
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

    /// Check an address (blocking): where it answers, what it is; with a password, whether it's accepted.
    pub fn probe(address: &str, password: Option<&str>) -> pb::UbersdrProbed {
        let mut r = pb::UbersdrProbed { address: address.to_string(), ..Default::default() };
        match ubersdr::probe(address) {
            Ok((url, d)) => {
                if let Some(p) = password.filter(|p| !p.trim().is_empty()) {
                    r.password = match ubersdr::admit(&url, &ubersdr::new_session_id(), Some(p.trim())) {
                        Ok(a) if a.bypassed => "accepted".into(),
                        Ok(_) | Err(ubersdr::Error::BadPassword) => "rejected".into(),
                        Err(e) => {
                            r.error = format!("the password couldn't be tried: {e}");
                            String::new()
                        }
                    };
                }
                r.url = url;
                r.description = Some(description_pb(&d));
            }
            Err(e) => r.error = e.to_string(),
        }
        r
    }

    /// What's been found so far.
    pub fn found(&self) -> pb::UbersdrFound {
        let p = self.public.lock();
        let l = self.local.lock();
        pb::UbersdrFound {
            local: l.found.values().cloned().collect(),
            public: p.list.clone(),
            public_fetched_ms: p.fetched_ms,
            public_error: p.error.clone(),
            local_done: !l.searching,
        }
    }

    /// Look: on the network (a fresh search each time; what was found stays meanwhile) and in the public list (when
    /// it's stale, or on `refresh` once a minute at most). Results come as `found_v` changes.
    pub fn browse(self: &Arc<Self>, local: bool, public: bool, refresh: bool) {
        if public {
            let mut p = self.public.lock();
            let stale =
                p.fetched.is_none_or(|t| t.elapsed() > PUBLIC_FRESH || (refresh && t.elapsed() > PUBLIC_REFRESH_MIN));
            if stale && !p.fetching {
                p.fetching = true;
                let me = self.clone();
                std::thread::spawn(move || {
                    let r = ubersdr::public_instances();
                    let mut p = me.public.lock();
                    p.fetching = false;
                    match r {
                        Ok(list) => {
                            p.list = list.iter().filter(|i| !i.url.is_empty()).map(public_pb).collect();
                            p.fetched = Some(Instant::now());
                            p.fetched_ms = now_ms();
                            p.error.clear();
                        }
                        Err(e) => {
                            tracing::info!("ubersdr: the public list: {e}");
                            p.error = e.to_string();
                            // (not again at once)
                            p.fetched = Some(Instant::now() - PUBLIC_FRESH + PUBLIC_REFRESH_MIN);
                        }
                    }
                    drop(p);
                    me.found_v.send_modify(|v| *v += 1);
                });
            }
        }
        if local {
            let mut l = self.local.lock();
            if !l.searching {
                l.searching = true;
                drop(l);
                self.found_v.send_modify(|v| *v += 1);
                let me = self.clone();
                std::thread::spawn(move || me.search_local());
            }
        }
    }

    fn search_local(self: Arc<Self>) {
        let done = |me: &Arc<Self>| {
            me.local.lock().searching = false;
            me.found_v.send_modify(|v| *v += 1);
        };
        let daemon = match mdns_sd::ServiceDaemon::new() {
            Ok(d) => d,
            Err(e) => {
                tracing::info!("ubersdr: no network search: {e}");
                return done(&self);
            }
        };
        let rx = match daemon.browse("_ubersdr._tcp.local.") {
            Ok(r) => r,
            Err(e) => {
                tracing::info!("ubersdr: no network search: {e}");
                let _ = daemon.shutdown();
                return done(&self);
            }
        };
        let until = Instant::now() + LOCAL_SEARCH;
        let mut seen = std::collections::HashSet::new();
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            let Ok(ev) = rx.recv_timeout(left) else { break };
            let mdns_sd::ServiceEvent::ServiceResolved(info) = ev else { continue };
            let name = mdns_sd::instance_name_unescaped(info.get_fullname());
            if !seen.insert(name.clone()) {
                continue;
            }
            let path = info.get_property_val_str("path").unwrap_or("").trim_end_matches('/').to_string();
            let path = if path.is_empty() || path.starts_with('/') { path } else { format!("/{path}") };
            let port = info.get_port();
            let mut addrs: Vec<std::net::Ipv4Addr> = info.get_addresses_v4().into_iter().collect();
            addrs.sort();
            // Confirmed by its description (the first address that answers), off the search's thread.
            let me = self.clone();
            std::thread::spawn(move || {
                for a in addrs {
                    let url = format!("http://{a}:{port}{path}");
                    if let Ok(d) = ubersdr::describe(&url) {
                        me.local.lock().found.insert(
                            name.clone(),
                            pb::UbersdrLocal { mdns: name.clone(), url, description: Some(description_pb(&d)) },
                        );
                        me.found_v.send_modify(|v| *v += 1);
                        return;
                    }
                }
            });
        }
        let _ = daemon.stop_browse("_ubersdr._tcp.local.");
        let _ = daemon.shutdown();
        // (the descriptions asked for have a moment to come in)
        std::thread::sleep(Duration::from_secs(2));
        done(&self);
    }
}

pub fn rx_state(r: &engine::remote::UbersdrRx) -> pb::UbersdrRxState {
    use engine::remote::Phase;
    let s = r.status.lock().clone();
    pb::UbersdrRxState {
        instance_id: r.target.instance_id,
        label: r.target.label.clone(),
        url: r.target.url.clone(),
        phase: match s.phase {
            Phase::Connecting => pb::ubersdr_rx_state::Phase::Connecting,
            Phase::Live => pb::ubersdr_rx_state::Phase::Live,
            Phase::Retrying => pb::ubersdr_rx_state::Phase::Retrying,
            Phase::Ended => pb::ubersdr_rx_state::Phase::Ended,
            Phase::Check => pb::ubersdr_rx_state::Phase::Check,
        } as i32,
        message: s.message,
        description: s.description.as_ref().map(description_pb),
        ends_ms: s.ends_ms,
        bypassed: s.bypassed,
        latency_ms: s.latency_ms,
        retry_ms: s.retry_ms,
        iq: s.iq,
        session_timeout_s: s.session_timeout_s,
        idle_ends_ms: s.idle_ends_ms,
        daily_ends_ms: s.daily_ends_ms,
        check_url: s.check_url,
        check_ends_ms: s.check_ends_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::remote::Passes as _;

    #[test]
    fn saved_list_keeps_passwords_from_pages() {
        let db = Arc::new(station::Db::memory());
        let u = Ubersdr::new(db.clone());
        let s = Saved {
            id: 3,
            label: "Test".into(),
            url: "http://192.0.2.1:8080".into(),
            origin: "manual".into(),
            password: Some("secret".into()),
            ..Default::default()
        };
        u.saved.lock().push(s.clone());
        u.store(&[s]);
        let pbs = u.instances();
        assert_eq!(pbs.instances.len(), 1);
        assert!(pbs.instances[0].password_set);
        assert!(!format!("{pbs:?}").contains("secret"));
        // kept in the database, back on a restart
        let u2 = Ubersdr::new(db);
        assert_eq!(u2.target(3).unwrap().password.as_deref(), Some("secret"));
        assert!(u2.delete(3) && !u2.delete(3) && u2.instances().instances.is_empty());
    }

    #[test]
    fn a_human_checks_pass_is_its_own_sessions_until_it_runs_out() {
        const A: &str = "https://sdr.example";
        let db = Arc::new(station::Db::memory());
        let (me, you) = (
            db.create_session("Me", &BTreeMap::new()).unwrap().id,
            db.create_session("You", &BTreeMap::new()).unwrap().id,
        );
        let u = Ubersdr::new(db.clone());
        u.passes(&me).keep(A, "p4ss", 3600);
        assert_eq!(u.passes(&me).get(A).as_deref(), Some("p4ss"));
        assert_eq!(u.passes(&you).get(A), None, "another person does their own");
        assert_eq!(u.passes(&me).get("https://other.example"), None);
        assert_eq!(u.pass(&me, A, now_ms() + 3_700_000), None);
        // back on a restart; in no backup
        assert_eq!(Ubersdr::new(db.clone()).passes(&me).get(A).as_deref(), Some("p4ss"));
        assert!(!db.snapshot().unwrap().windows(4).any(|w| w == b"p4ss"));
        // gone once it has run out, or with its session
        u.passes(&you).keep(A, "0ld", 0);
        assert!(!db.setting(station::HUMAN_PASSES).unwrap().contains("0ld"));
        db.delete_session(&me).unwrap();
        u.passes(&you).keep(A, "new", 60);
        assert!(!db.setting(station::HUMAN_PASSES).unwrap().contains("p4ss"));
    }

    #[test]
    fn labels_are_cleaned() {
        assert_eq!(clean_label("  a\nb  "), "ab");
        assert_eq!(clean_label(&"x".repeat(100)).len(), 60);
    }
}
