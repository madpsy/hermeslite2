//! MQTT station automation: the server's client of a broker (MQTT 3.1.1, QoS 0, TLS if asked), set up by signed-in
//! pages and kept in the database (its password never goes back to a page). It publishes the radios' state, the
//! transmitters' state and the decodes the server has (each its own switch), subscribes to topics the operator
//! chooses (their latest values shown on the panadapter, a log in the MQTT window), publishes the operator's buttons,
//! and takes the commands under the prefix: antenna names (always) and CW to send (off unless switched on). CW goes
//! to the page that serves the radio's CAT, as a CAT program's commands do: the page's own checks apply (never a way
//! around them), and nothing is sent while no page serves it.

pub mod packet;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use packet::Packet;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, watch};
use wire::pb;

use crate::App;
use crate::access::{self, Level};

const SETTING: &str = "mqtt";
pub const MAX_SUBS: usize = 32;
pub const MAX_BUTTONS: usize = 12;
const LOG_LINES: usize = 60;
const KEEP_ALIVE_S: u16 = 60;
const BACKOFF_MIN: Duration = Duration::from_secs(5);
const BACKOFF_MAX: Duration = Duration::from_secs(60);
/// The radios' and transmitters' state looked at this often (published when it changed).
const STATE_EVERY: Duration = Duration::from_millis(250);
/// A transmitter's state while its meters move: at most this often.
const TX_EVERY: Duration = Duration::from_millis(500);
/// The pages told at most this often.
const PAGES_EVERY: Duration = Duration::from_millis(250);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sub {
    pub topic: String,
    #[serde(default)]
    pub display: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Button {
    pub label: String,
    pub topic: String,
    #[serde(default)]
    pub payload: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub tls: bool,
    /// A CA certificate (PEM) on the server's computer; empty: the public CAs.
    pub ca_file: String,
    pub client_id: String,
    pub prefix: String,
    pub subs: Vec<Sub>,
    pub buttons: Vec<Button>,
    pub pub_radio_state: bool,
    pub pub_tx_state: bool,
    pub pub_decodes: bool,
    pub sub_cw_transmit: bool,
}

impl Default for Config {
    fn default() -> Self {
        let mut b = [0u8; 3];
        let _ = getrandom::fill(&mut b);
        Config {
            enabled: false,
            host: "localhost".into(),
            port: 1883,
            user: String::new(),
            password: String::new(),
            tls: false,
            ca_file: String::new(),
            client_id: format!("hl2trx-{:02x}{:02x}{:02x}", b[0], b[1], b[2]),
            prefix: "hl2trx".into(),
            subs: Vec::new(),
            buttons: Vec::new(),
            pub_radio_state: false,
            pub_tx_state: false,
            pub_decodes: true,
            sub_cw_transmit: false,
        }
    }
}

/// The settings as a page sees them: the password only as whether there is one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PageConfig {
    #[serde(flatten)]
    pub cfg: Config,
    pub has_password: bool,
}

/// A page's change: the settings, the password only if it gives one ("" clears it).
#[derive(Clone, Debug, Deserialize)]
pub struct PageUpdate {
    #[serde(flatten)]
    pub cfg: Config,
    #[serde(default)]
    pub new_password: Option<String>,
}

impl Config {
    pub fn for_page(&self) -> PageConfig {
        PageConfig { has_password: !self.password.is_empty(), cfg: Config { password: String::new(), ..self.clone() } }
    }

    /// Made sane, or why not.
    pub fn clean(mut self) -> Result<Self, String> {
        self.host = self.host.trim().to_string();
        if self.host.is_empty() || self.host.len() > 253 || self.host.chars().any(|c| c.is_whitespace() || c == '/') {
            return Err("the broker's host isn't a host name or address".into());
        }
        if self.port == 0 {
            return Err("the broker's port must be 1–65535".into());
        }
        self.user = self.user.trim().chars().take(200).collect();
        self.ca_file = self.ca_file.trim().to_string();
        self.client_id = self
            .client_id
            .trim()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c))
            .take(64)
            .collect();
        if self.client_id.is_empty() {
            self.client_id = Config::default().client_id;
        }
        self.prefix = self.prefix.trim().trim_matches('/').to_string();
        if self.prefix.is_empty() {
            self.prefix = "hl2trx".into();
        }
        if !packet::valid_topic(&self.prefix) {
            return Err(format!("the prefix {} can't be a topic (no + or #)", self.prefix));
        }
        self.subs.retain(|s| !s.topic.trim().is_empty());
        for s in &mut self.subs {
            s.topic = s.topic.trim().to_string();
            if !packet::valid_filter(&s.topic) {
                return Err(format!("{} isn't a topic to subscribe to", s.topic));
            }
        }
        self.subs.truncate(MAX_SUBS);
        self.buttons.retain(|b| !b.topic.trim().is_empty());
        for b in &mut self.buttons {
            b.topic = b.topic.trim().to_string();
            b.label = b.label.trim().chars().take(24).collect();
            if b.label.is_empty() {
                b.label = b.topic.chars().take(24).collect();
            }
            b.payload = b.payload.chars().take(4096).collect();
            if !packet::valid_topic(&b.topic) {
                return Err(format!("{} isn't a topic to publish to (no + or #)", b.topic));
            }
        }
        self.buttons.truncate(MAX_BUTTONS);
        Ok(self)
    }

    /// Every topic subscribed to: the operator's, the antenna names, CW if it's on.
    pub fn filters(&self) -> Vec<String> {
        let mut f: Vec<String> = self.subs.iter().map(|s| s.topic.clone()).collect();
        f.push(format!("{}/antenna/name/+", self.prefix));
        f.push(format!("{}/antenna/names", self.prefix));
        if self.sub_cw_transmit {
            f.push(format!("{}/cw/transmit", self.prefix));
        }
        f.dedup();
        f
    }
}

enum Out {
    Publish { topic: String, payload: Vec<u8>, retain: bool, log: bool },
    Reconfigure,
}

/// What an incoming message asks of the station.
#[derive(Debug, PartialEq)]
pub enum Command {
    /// A radio (its id or name; "" the only one) to be called this.
    Antenna {
        radio: String,
        name: String,
    },
    Cw {
        radio: String,
        text: String,
        wpm: u32,
        stop: bool,
    },
}

/// The commands a message carries (none: not one of ours).
pub fn command(cfg: &Config, topic: &str, payload: &[u8]) -> Vec<Command> {
    let p = &cfg.prefix;
    let text = String::from_utf8_lossy(payload).trim().to_string();
    if let Some(radio) = topic.strip_prefix(&format!("{p}/antenna/name/")) {
        return vec![Command::Antenna { radio: radio.to_string(), name: text.chars().take(100).collect() }];
    }
    if topic == format!("{p}/antenna/names") {
        let Ok(serde_json::Value::Object(m)) = serde_json::from_str::<serde_json::Value>(&text) else { return vec![] };
        return m
            .into_iter()
            .filter_map(|(k, v)| v.as_str().map(|n| Command::Antenna { radio: k, name: n.chars().take(100).collect() }))
            .collect();
    }
    if cfg.sub_cw_transmit && topic == format!("{p}/cw/transmit") {
        // JSON {"text", "speed_wpm"?, "radio"?, "stop"?}, or the text itself.
        let (t, wpm, radio, stop) = match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(serde_json::Value::Object(o)) => (
                o.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                o.get("speed_wpm").and_then(|v| v.as_f64()).map_or(0, |w| w.round().clamp(5.0, 60.0) as u32),
                o.get("radio").map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string)).unwrap_or_default(),
                o.get("stop").and_then(|v| v.as_bool()).unwrap_or(false),
            ),
            _ => (text.clone(), 0, String::new(), false),
        };
        let t: String = t.chars().filter(|c| !c.is_control()).take(200).collect();
        if t.trim().is_empty() && !stop {
            return vec![];
        }
        return vec![Command::Cw { radio, text: t, wpm, stop }];
    }
    vec![]
}

/// The radio a command means among those held (id, name): by id or name, or the only one.
pub fn which(radio: &str, held: &[(u32, String)]) -> Result<u32, String> {
    let r = radio.trim();
    if r.is_empty() {
        return match held {
            [(id, _)] => Ok(*id),
            [] => Err("no radio is in use".into()),
            _ => Err("more than one radio is in use: say which (\"radio\": its name or number)".into()),
        };
    }
    held.iter()
        .find(|(id, name)| id.to_string() == r || name.eq_ignore_ascii_case(r))
        .map(|(id, _)| *id)
        .ok_or_else(|| format!("no radio {r} in use"))
}

/// A radio's state as published ({prefix}/radio/state): what's known only.
pub fn radio_json(id: u32, name: &str, tx: &engine::TxStatus, cat: Option<&pb::CatState>) -> serde_json::Value {
    let mut o = serde_json::json!({ "radio": name, "id": id, "connected": true, "tx": tx.keyed });
    if let Some(c) = cat {
        o["freq"] = c.rx_hz.into();
        o["mode"] = c.rx_mode.clone().into();
        if c.split {
            o["tx_freq"] = c.tx_hz.into();
        }
    } else if tx.freq_hz > 0.0 {
        o["freq"] = (tx.freq_hz.round() as u64).into();
    }
    if tx.max_power_w > 0.0 {
        o["max_power_w"] = ((tx.max_power_w as f64 * 10.0).round() / 10.0).into();
    }
    o
}

/// A transmitter's state ({prefix}/tx/state).
pub fn tx_json(id: u32, name: &str, tx: &engine::TxStatus) -> serde_json::Value {
    let r1 = |v: f32| (v as f64 * 10.0).round() / 10.0;
    let mut o = serde_json::json!({ "radio": name, "id": id, "keyed": tx.keyed, "ptt": tx.ptt, "tune": tx.tune, "fwd_w": r1(tx.fwd_w), "cw_pending": tx.cw_pending });
    if let Some(s) = tx.swr.filter(|s| s.is_finite()) {
        o["swr"] = ((s as f64 * 100.0).round() / 100.0).into();
    }
    if let Some(r) = &tx.refused {
        o["refused"] = r.clone().into();
    }
    if let Some(r) = &tx.reason {
        o["reason"] = r.clone().into();
    }
    o
}

/// Whether a cycle's decodes are published: all but JS8's spots ("CALL: GRID"), as its messages come whole (with
/// `no_psk`) and say the same stations.
pub fn published(mode: &str, no_psk: bool) -> bool {
    mode != "JS8" || no_psk
}

/// One decode as published ({prefix}/decode).
pub fn decode_json(c: &crate::report::Cycle, skimmer: bool) -> Vec<serde_json::Value> {
    let mut out: Vec<serde_json::Value> = c
        .ft
        .iter()
        .map(|h| serde_json::json!({ "mode": c.mode, "dial_hz": c.dial_hz.round() as u64, "time_ms": c.period_ms, "snr": h.snr, "dt": (h.dt as f64 * 10.0).round() / 10.0, "freq_hz": h.freq.round() as i64, "message": h.message, "skimmer": skimmer }))
        .collect();
    out.extend(c.wspr.iter().map(|l| serde_json::json!({ "mode": c.mode, "dial_hz": c.dial_hz.round() as u64, "time_ms": c.period_ms, "line": l, "skimmer": skimmer })));
    out
}

pub struct Mqtt {
    db: Arc<station::Db>,
    cfg: Mutex<Config>,
    state: watch::Sender<pb::MqttState>,
    out: mpsc::UnboundedSender<Out>,
    rx: Mutex<Option<mpsc::UnboundedReceiver<Out>>>,
    /// Decodes published lately (several pages give the same cycle).
    seen: Mutex<HashMap<String, Instant>>,
}

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

impl Mqtt {
    pub fn new(db: Arc<station::Db>) -> Arc<Self> {
        let cfg = db.setting(SETTING).and_then(|j| serde_json::from_str::<Config>(&j).ok()).unwrap_or_default();
        let (state, _) = watch::channel(pb::MqttState {
            enabled: cfg.enabled,
            buttons: cfg.buttons.iter().map(|b| b.label.clone()).collect(),
            ..Default::default()
        });
        let (out, rx) = mpsc::unbounded_channel();
        Arc::new(Mqtt { db, cfg: Mutex::new(cfg), state, out, rx: Mutex::new(Some(rx)), seen: Mutex::default() })
    }

    /// The client's task, with what it needs of the server: started once.
    pub fn start(self: &Arc<Self>, station: Arc<station::Station>, links: Arc<crate::links::Links>) {
        if let Some(rx) = self.rx.lock().take() {
            tokio::spawn(self.clone().run(rx, station, links));
        }
    }

    pub fn subscribe(&self) -> watch::Receiver<pb::MqttState> {
        self.state.subscribe()
    }

    pub fn config(&self) -> Config {
        self.cfg.lock().clone()
    }

    pub fn set_config(&self, mut c: Config, new_password: Option<String>) {
        {
            let mut g = self.cfg.lock();
            c.password = new_password.unwrap_or_else(|| g.password.clone());
            *g = c.clone();
        }
        self.db.set_setting(SETTING, Some(&serde_json::to_string(&c).unwrap_or_default()));
        self.state.send_modify(|s| {
            s.enabled = c.enabled;
            s.buttons = c.buttons.iter().map(|b| b.label.clone()).collect();
            s.displays.retain(|d| c.subs.iter().any(|x| x.display && x.topic == d.topic));
        });
        let _ = self.out.send(Out::Reconfigure);
    }

    /// Publish a button's payload.
    pub fn button(&self, i: usize) -> Result<(), String> {
        let c = self.config();
        let b = c.buttons.get(i).ok_or("no such button")?;
        if !self.state.borrow().connected {
            return Err("not connected to the broker".into());
        }
        let _ = self.out.send(Out::Publish {
            topic: b.topic.clone(),
            payload: b.payload.clone().into_bytes(),
            retain: false,
            log: true,
        });
        Ok(())
    }

    /// A decoder's cycle (a page's, or the skimmer's): each decode published once, if that's on.
    pub fn decodes(&self, c: &crate::report::Cycle, skimmer: bool) {
        let cfg = self.cfg.lock();
        if !cfg.enabled || !cfg.pub_decodes || !self.state.borrow().connected {
            return;
        }
        let topic = format!("{}/decode", cfg.prefix);
        drop(cfg);
        let now = Instant::now();
        let mut seen = self.seen.lock();
        seen.retain(|_, t| now.duration_since(*t) < Duration::from_secs(600));
        for j in decode_json(c, skimmer) {
            let key = format!(
                "{}|{}|{}|{}",
                c.mode,
                c.dial_hz.round(),
                c.period_ms,
                j.get("message").or(j.get("line")).map(|v| v.to_string()).unwrap_or_default()
            );
            if seen.insert(key, now).is_none() {
                let _ = self.out.send(Out::Publish {
                    topic: topic.clone(),
                    payload: j.to_string().into_bytes(),
                    retain: false,
                    log: false,
                });
            }
        }
    }

    fn status(&self, connected: bool, status: &str) {
        self.state.send_if_modified(|s| {
            let ch = s.connected != connected || s.status != status;
            s.connected = connected;
            s.status = status.into();
            ch
        });
    }

    async fn run(
        self: Arc<Self>,
        mut rx: mpsc::UnboundedReceiver<Out>,
        station: Arc<station::Station>,
        links: Arc<crate::links::Links>,
    ) {
        let mut backoff = BACKOFF_MIN;
        loop {
            let c = self.config();
            if !c.enabled {
                self.status(false, "off");
                loop {
                    match rx.recv().await {
                        None => return,
                        Some(Out::Reconfigure) => break,
                        Some(_) => {}
                    }
                }
                backoff = BACKOFF_MIN;
                continue;
            }
            // (anything asked meanwhile is for the settings about to be used, or for a broker not there)
            while rx.try_recv().is_ok() {}
            let c = self.config();
            if !c.enabled {
                continue;
            }
            self.status(false, &format!("connecting to {}:{}…", c.host, c.port));
            let r = match connect(&c).await {
                Ok(s) => self.session(&c, s, &mut rx, &station, &links, &mut backoff).await,
                Err(e) => Err(e),
            };
            let why = match r {
                Ok(()) => continue,
                Err(e) => e,
            };
            tracing::info!("MQTT: {why}");
            self.status(false, &format!("{why} (again in {} s)", backoff.as_secs()));
            let wait = tokio::time::sleep(backoff);
            tokio::pin!(wait);
            backoff = (backoff * 2).min(BACKOFF_MAX);
            loop {
                tokio::select! {
                    _ = &mut wait => break,
                    m = rx.recv() => match m {
                        None => return,
                        Some(Out::Reconfigure) => { backoff = BACKOFF_MIN; break }
                        Some(_) => {}
                    },
                }
            }
        }
    }

    /// Connected: CONNECT, the subscriptions, then messages each way. Ok: the settings changed.
    async fn session(
        &self,
        c: &Config,
        mut s: Box<dyn Stream>,
        rx: &mut mpsc::UnboundedReceiver<Out>,
        station: &Arc<station::Station>,
        links: &Arc<crate::links::Links>,
        backoff: &mut Duration,
    ) -> Result<(), String> {
        let w = |e: std::io::Error| format!("the broker's connection: {e}");
        let user = (!c.user.is_empty()).then_some(c.user.as_str());
        let pass = (!c.password.is_empty()).then_some(c.password.as_str());
        s.write_all(&packet::connect(&c.client_id, user, pass, KEEP_ALIVE_S)).await.map_err(w)?;
        let mut buf: Vec<u8> = Vec::new();
        let first = tokio::time::timeout(Duration::from_secs(10), read_packet(&mut s, &mut buf))
            .await
            .map_err(|_| "the broker didn't answer".to_string())??;
        match first {
            Packet::ConnAck { code: 0 } => {}
            Packet::ConnAck { code } => return Err(packet::connack_text(code).into()),
            _ => return Err("the broker answered something else".into()),
        }
        *backoff = BACKOFF_MIN;
        s.write_all(&packet::subscribe(1, &c.filters())).await.map_err(w)?;
        self.status(true, &format!("connected to {}:{}", c.host, c.port));
        tracing::info!("MQTT: connected to {}:{}", c.host, c.port);
        let mut ping = tokio::time::interval(Duration::from_secs(KEEP_ALIVE_S as u64 / 2));
        ping.tick().await;
        let mut look = tokio::time::interval(STATE_EVERY);
        look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last_heard = Instant::now();
        // (what was last published for each radio, and when a transmitter's was)
        let mut radios: BTreeMap<u32, (String, serde_json::Value)> = BTreeMap::new();
        let mut txs: BTreeMap<u32, (serde_json::Value, Instant)> = BTreeMap::new();
        let mut log: VecDeque<pb::MqttLine> = self.state.borrow().log.iter().cloned().collect();
        let mut displays: BTreeMap<String, pb::MqttValue> =
            self.state.borrow().displays.iter().map(|d| (d.topic.clone(), d.clone())).collect();
        let mut dirty = false;
        let mut told = Instant::now();
        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<(String, String)>();
        let (mut rd, mut wr) = tokio::io::split(s);
        // (the reading half on its own task: a packet half read is never lost to the select below)
        let (pk_tx, mut pk_rx) = mpsc::channel::<Result<Packet, String>>(64);
        let reader = tokio::spawn(async move {
            let mut buf = buf;
            loop {
                let r = read_packet(&mut rd, &mut buf).await;
                let end = r.is_err();
                if pk_tx.send(r).await.is_err() || end {
                    return;
                }
            }
        });
        let result = loop {
            tokio::select! {
                p = pk_rx.recv() => {
                    let p = match p { Some(Ok(p)) => p, Some(Err(e)) => break Err(e), None => break Err("the broker's connection closed".into()) };
                    last_heard = Instant::now();
                    if let Packet::Publish { topic, payload, qos, id, .. } = p {
                        if qos == 1 && let Some(i) = id && let Err(e) = wr.write_all(&packet::puback(i)).await {
                            break Err(w(e));
                        }
                        let text = String::from_utf8_lossy(&payload).chars().take(500).collect::<String>();
                        push_log(&mut log, pb::MqttLine { time_ms: crate::spots::now_ms(), topic: topic.clone(), payload: text.clone(), out: false });
                        if c.subs.iter().any(|s| s.display && packet::matches(&s.topic, &topic)) {
                            displays.insert(topic.clone(), pb::MqttValue { topic: topic.clone(), value: text.chars().take(80).collect(), time_ms: crate::spots::now_ms() });
                        }
                        dirty = true;
                        for cmd in command(c, &topic, &payload) {
                            act(cmd, station, links, &cmd_tx);
                        }
                    }
                }
                m = rx.recv() => match m {
                    None | Some(Out::Reconfigure) => break Ok(()),
                    Some(Out::Publish { topic, payload, retain, log: l }) => {
                        if l {
                            push_log(&mut log, pb::MqttLine { time_ms: crate::spots::now_ms(), topic: topic.clone(), payload: String::from_utf8_lossy(&payload).chars().take(500).collect(), out: true });
                            dirty = true;
                        }
                        if let Err(e) = wr.write_all(&packet::publish(&topic, &payload, retain)).await {
                            break Err(w(e));
                        }
                    }
                },
                Some((topic, text)) = cmd_rx.recv() => {
                    // (a command's outcome: published, and in the log)
                    push_log(&mut log, pb::MqttLine { time_ms: crate::spots::now_ms(), topic: topic.clone(), payload: text.clone(), out: true });
                    dirty = true;
                    if let Err(e) = wr.write_all(&packet::publish(&format!("{}/{topic}", c.prefix), text.as_bytes(), false)).await {
                        break Err(w(e));
                    }
                }
                _ = ping.tick() => {
                    if last_heard.elapsed() > Duration::from_secs(KEEP_ALIVE_S as u64 * 3 / 2) {
                        break Err("the broker stopped answering".into());
                    }
                    if let Err(e) = wr.write_all(&packet::PINGREQ).await {
                        break Err(w(e));
                    }
                }
                _ = look.tick() => {
                    let mut msgs = Vec::new();
                    if c.pub_radio_state || c.pub_tx_state {
                        let held = station.held();
                        for h in &held {
                            let tx = h.engine.tx.status.lock().clone();
                            if c.pub_radio_state {
                                let cat = links.existing(&h.mac).and_then(|l| l.hub.state());
                                let j = radio_json(h.id, &h.name, &tx, cat.as_ref());
                                if radios.get(&h.id).is_none_or(|(_, v)| *v != j) {
                                    msgs.push((format!("{}/radio/state", c.prefix), j.to_string()));
                                    radios.insert(h.id, (h.name.clone(), j));
                                }
                            }
                            if c.pub_tx_state {
                                let j = tx_json(h.id, &h.name, &tx);
                                let due = match txs.get(&h.id) {
                                    None => true,
                                    Some((v, at)) => *v != j && (v["keyed"] != j["keyed"] || at.elapsed() >= TX_EVERY),
                                };
                                if due {
                                    msgs.push((format!("{}/tx/state", c.prefix), j.to_string()));
                                    txs.insert(h.id, (j, Instant::now()));
                                }
                            }
                        }
                        // A radio let go: said once.
                        let gone: Vec<u32> = radios.keys().filter(|id| !held.iter().any(|h| h.id == **id)).copied().collect();
                        for id in gone {
                            let (name, _) = radios.remove(&id).unwrap();
                            txs.remove(&id);
                            msgs.push((format!("{}/radio/state", c.prefix), serde_json::json!({ "radio": name, "id": id, "connected": false }).to_string()));
                        }
                    }
                    let mut failed = None;
                    for (t, p) in msgs {
                        if let Err(e) = wr.write_all(&packet::publish(&t, p.as_bytes(), false)).await {
                            failed = Some(w(e));
                            break;
                        }
                    }
                    if let Some(e) = failed {
                        break Err(e);
                    }
                    if dirty && told.elapsed() >= PAGES_EVERY {
                        dirty = false;
                        told = Instant::now();
                        self.state.send_modify(|s| {
                            s.log = log.iter().cloned().collect();
                            s.displays = displays.values().cloned().collect();
                        });
                    }
                }
            }
        };
        reader.abort();
        if result.is_ok() {
            let _ = wr.write_all(&packet::DISCONNECT).await;
        }
        self.state.send_modify(|s| {
            s.log = log.into_iter().collect();
            s.displays = displays.into_values().collect();
        });
        result
    }
}

fn push_log(log: &mut VecDeque<pb::MqttLine>, l: pb::MqttLine) {
    log.push_back(l);
    while log.len() > LOG_LINES {
        log.pop_front();
    }
}

/// A command carried out: antenna names at once; CW through the radio's CAT page (its answer published as
/// {prefix}/cw/result).
fn act(
    cmd: Command,
    station: &Arc<station::Station>,
    links: &Arc<crate::links::Links>,
    done: &mpsc::UnboundedSender<(String, String)>,
) {
    let held: Vec<(u32, String)> = station.held().into_iter().map(|h| (h.id, h.name)).collect();
    match cmd {
        Command::Antenna { radio, name } => {
            // (any radio the station has, held or not)
            let all: Vec<(u32, String)> = station.radios().into_iter().map(|r| (r.id, r.name)).collect();
            let r = which(&radio, &all).and_then(|id| station.set_antenna(id, &name));
            if let Err(e) = r {
                let _ = done.send(("antenna/result".into(), serde_json::json!({ "ok": false, "why": e }).to_string()));
            }
        }
        Command::Cw { radio, text, wpm, stop } => {
            let id = match which(&radio, &held) {
                Ok(id) => id,
                Err(e) => {
                    let _ = done.send(("cw/result".into(), serde_json::json!({ "ok": false, "why": e }).to_string()));
                    return;
                }
            };
            let Some(h) = station.held().into_iter().find(|h| h.id == id) else { return };
            let Some(link) = links.existing(&h.mac) else {
                let _ = done.send(("cw/result".into(), serde_json::json!({ "ok": false, "why": "no page serves this radio's CAT (turn CAT on in a page)" }).to_string()));
                return;
            };
            let done = done.clone();
            tokio::spawn(async move {
                let (code, why) = link.hub.command(pb::cat_command::Op::Cw(pb::CatCw { text, wpm, stop })).await;
                let why = if code == 0 {
                    String::new()
                } else if why.is_empty() {
                    format!("refused ({code})")
                } else {
                    why
                };
                let _ = done.send((
                    "cw/result".into(),
                    serde_json::json!({ "ok": code == 0, "radio": h.name, "why": why }).to_string(),
                ));
            });
        }
    }
}

async fn read_packet<R: AsyncRead + Unpin>(r: &mut R, buf: &mut Vec<u8>) -> Result<Packet, String> {
    loop {
        if buf.len() >= 2
            && let Some((hl, n)) = packet::remaining(&buf[1..])?
        {
            if n > packet::MAX_PACKET {
                return Err("the broker sent a packet too big to take".into());
            }
            if buf.len() >= 1 + hl + n {
                let first = buf[0];
                let body: Vec<u8> = buf[1 + hl..1 + hl + n].to_vec();
                buf.drain(..1 + hl + n);
                return packet::parse(first, &body);
            }
        }
        let mut chunk = [0u8; 4096];
        let k = r.read(&mut chunk).await.map_err(|e| format!("the broker's connection: {e}"))?;
        if k == 0 {
            return Err("the broker closed the connection".into());
        }
        buf.extend_from_slice(&chunk[..k]);
    }
}

async fn connect(c: &Config) -> Result<Box<dyn Stream>, String> {
    let tcp = tokio::time::timeout(Duration::from_secs(10), tokio::net::TcpStream::connect((c.host.as_str(), c.port)))
        .await
        .map_err(|_| format!("{}:{} didn't answer", c.host, c.port))?
        .map_err(|e| format!("couldn't connect to {}:{}: {e}", c.host, c.port))?;
    let _ = tcp.set_nodelay(true);
    if !c.tls {
        return Ok(Box::new(tcp));
    }
    use tokio_rustls::rustls;
    use tokio_rustls::rustls::pki_types::pem::PemObject;
    let mut roots = rustls::RootCertStore::empty();
    if c.ca_file.is_empty() {
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    } else {
        let pem = std::fs::read(&c.ca_file).map_err(|e| format!("the CA certificate {}: {e}", c.ca_file))?;
        for cert in rustls::pki_types::CertificateDer::pem_slice_iter(&pem) {
            let cert = cert.map_err(|e| format!("the CA certificate {}: {e}", c.ca_file))?;
            roots.add(cert).map_err(|e| format!("the CA certificate {}: {e}", c.ca_file))?;
        }
        if roots.is_empty() {
            return Err(format!("no certificate in {}", c.ca_file));
        }
    }
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(c.host.clone())
        .map_err(|_| format!("{} isn't a name TLS can check", c.host))?;
    let s = tokio::time::timeout(
        Duration::from_secs(10),
        tokio_rustls::TlsConnector::from(Arc::new(cfg)).connect(name, tcp),
    )
    .await
    .map_err(|_| "the broker's TLS didn't answer".to_string())?
    .map_err(|e| format!("TLS with the broker: {e}"))?;
    Ok(Box::new(s))
}

fn may(app: &App, peer: SocketAddr, h: &HeaderMap, change: bool) -> Result<(), Response> {
    if app.access.level(peer, h) < Level::Full || (change && !access::same_origin(h)) {
        return Err(
            (StatusCode::FORBIDDEN, Json(serde_json::json!({ "error": "sign in to set up MQTT" }))).into_response()
        );
    }
    Ok(())
}

/// GET /api/mqtt: the settings (signed in; no password).
pub async fn get(State(app): State<Arc<App>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap) -> Response {
    if let Err(r) = may(&app, peer, &h, false) {
        return r;
    }
    Json(app.mqtt.config().for_page()).into_response()
}

/// PUT /api/mqtt: new settings (signed in).
pub async fn put(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Json(u): Json<PageUpdate>,
) -> Response {
    if let Err(r) = may(&app, peer, &h, true) {
        return r;
    }
    match u.cfg.clean() {
        Ok(c) => {
            app.mqtt.set_config(c, u.new_password.map(|p| p.chars().take(500).collect()));
            Json(app.mqtt.config().for_page()).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

#[derive(Deserialize)]
pub struct Press {
    pub button: usize,
}

/// POST /api/mqtt/button: a publish button pressed (signed in).
pub async fn button(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Json(p): Json<Press>,
) -> Response {
    if let Err(r) = may(&app, peer, &h, true) {
        return r;
    }
    match app.mqtt.button(p.button) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => (StatusCode::CONFLICT, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

#[cfg(test)]
mod tests;
