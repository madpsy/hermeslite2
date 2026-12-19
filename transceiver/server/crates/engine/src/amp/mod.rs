//! Linear amplifiers with a link to the server computer (a serial port, or the network): their state read back, their
//! band following the transmit frequency, and the commands each one takes.
//!
//! One driver per protocol family (`acom`, `elecraft`, `spe`, `rfkit`), each pure: bytes in, frames out, time passed in, so
//! every path is tested against the vendor's documents and captured traffic. Each family declares what it can do
//! (`Caps`); the page and the server decide everything from that, never from the family's name. The link to the port
//! (`Amp`, a thread) and band following (`Session`) are shared.
//!
//! Keying is never a driver's: the radio's PTT output keys the amplifier. A command that changes relays goes only while
//! the radio is unkeyed and the amplifier isn't transmitting; its band is changed only once the frequency has rested on
//! a band a moment (tuning across bands doesn't click every relay on the way).

pub mod acom;
pub mod elecraft;
pub mod net;
pub mod rfkit;
#[cfg(all(test, unix))]
mod sim;
pub mod spe;

use crate::tx::TxStatus;
use parking_lot::Mutex;
use std::io::{ErrorKind, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The families there are drivers for, by the id the settings keep.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Kind {
    #[default]
    Acom,
    Kxpa100,
    Kpa500,
    Kpa1500,
    Spe,
    Rfkit,
}

pub const KINDS: &[Kind] = &[Kind::Acom, Kind::Kxpa100, Kind::Kpa500, Kind::Kpa1500, Kind::Spe, Kind::Rfkit];

impl Kind {
    pub fn id(self) -> &'static str {
        match self {
            Kind::Acom => "acom",
            Kind::Kxpa100 => "kxpa100",
            Kind::Kpa500 => "kpa500",
            Kind::Kpa1500 => "kpa1500",
            Kind::Spe => "spe",
            Kind::Rfkit => "rfkit",
        }
    }

    pub fn from_id(id: &str) -> Option<Kind> {
        KINDS.iter().copied().find(|k| k.id() == id)
    }

    pub fn caps(self) -> &'static Caps {
        match self {
            Kind::Acom => &acom::CAPS,
            Kind::Kxpa100 => &elecraft::KXPA100_CAPS,
            Kind::Kpa500 => &elecraft::KPA500_CAPS,
            Kind::Kpa1500 => &elecraft::KPA1500_CAPS,
            Kind::Spe => &spe::CAPS,
            Kind::Rfkit => &rfkit::CAPS,
        }
    }

    /// A driver for it.
    pub fn driver(self, port: &str, now: Instant) -> Box<dyn Driver> {
        match self {
            Kind::Acom => Box::new(acom::Acom::new(port, now)),
            Kind::Kxpa100 => Box::new(elecraft::Elecraft::new(elecraft::Model::Kxpa100, port, now)),
            Kind::Kpa500 => Box::new(elecraft::Elecraft::new(elecraft::Model::Kpa500, port, now)),
            Kind::Kpa1500 => Box::new(elecraft::Elecraft::new(elecraft::Model::Kpa1500, port, now)),
            Kind::Spe => Box::new(spe::Spe::new(port, now)),
            Kind::Rfkit => Box::new(rfkit::Rfkit::new(port, now)),
        }
    }
}

/// How it's switched on from here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerOn {
    /// Not over its link.
    None,
    /// The port's DTR and RTS both raised until it answers (ACOM's remote power-on input).
    Lines,
    /// Frames the driver sends (KPA500: its boot loader's `P`).
    Command,
}

/// How the server reaches it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    /// A serial port.
    Serial,
    /// A serial port (its USB), or a TCP connection to this port on its LAN: the same protocol either way.
    SerialOrTcp(u16),
    /// Its REST API over HTTP on this port (network only).
    Http(u16),
}

impl Transport {
    /// Reached by a serial port.
    pub fn serial(self) -> bool {
        !matches!(self, Transport::Http(_))
    }

    /// Reached over the network: "tcp", "http" ("" not), and its default port.
    pub fn net(self) -> (&'static str, u16) {
        match self {
            Transport::Serial => ("", 0),
            Transport::SerialOrTcp(p) => ("tcp", p),
            Transport::Http(p) => ("http", p),
        }
    }

    /// Whether a port setting is a network address (else a serial port's name): always for a network-only family;
    /// for one with both, anything that isn't a serial device's name (`/dev/...`, `COM3`, `\\.\COM10`).
    pub fn is_net(self, port: &str) -> bool {
        match self {
            Transport::Serial => false,
            Transport::Http(_) => true,
            Transport::SerialOrTcp(_) => !net::looks_serial(port),
        }
    }
}

/// A reading an amplifier gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    /// Output power, reflected power, SWR at the antenna, drive (its input).
    Fwd,
    Rev,
    Swr,
    Drive,
    /// Its PA's (heat sink's) temperature.
    Temp,
    /// The PA's supply voltage, its high voltage (ACOM), its drain current.
    SupplyV,
    HighV,
    DrainA,
    /// What the PA turns into heat; the DC power it takes.
    Diss,
    DcIn,
    /// Its control supplies (ACOM: 5 V and 26 V).
    Rails,
    /// The drive's frequency as its own counter measures it.
    MeasuredKhz,
    /// Its total operating time.
    OpTime,
    /// The fan's step.
    Fan,
    /// The SWR before its tuner (SPE: at the ATU; KXPA100: the antenna's, measured in the tuner's last bypass).
    SwrAtu,
}

/// What a family can do. Static: what a unit reports (its model, a tuner fitted) refines it in `Status`.
#[derive(Debug)]
pub struct Caps {
    pub kind: Kind,
    pub maker: &'static str,
    /// The family as the Radios list names it.
    pub family: &'static str,
    /// The serial speeds it can be set to, the one to start with, and whether the link finds its speed itself
    /// (`Config::baud` 0: tried in turn until it answers).
    pub bauds: &'static [u32],
    pub default_baud: u32,
    pub baud_auto: bool,
    pub power_on: PowerOn,
    /// Its own switch-off, over the link.
    pub power_off: bool,
    /// It says when it transmits (else told from its output power).
    pub tx_reported: bool,
    /// Operate and standby can be set over the link (a tune that bypasses it puts it in standby first).
    pub standby: bool,
    /// Its band can be set over the link (band following is offered).
    pub band_set: bool,
    /// Transmitting can wait while it's in operate on another band (offered where a wrong band is a fault or a
    /// danger, not where it switches to the drive's band itself).
    pub guard: bool,
    /// The bands it has (`HAM` bits).
    pub bands: u16,
    pub readings: &'static [Reading],
    pub fault_clear: bool,
    /// Its tuner's mode (auto, manual, bypass) can be set (when one is fitted: `Status::atu`), and whether manual is one
    /// of them (KPA1500: in line or bypassed only).
    pub atu_modes: bool,
    pub atu_manual: bool,
    /// Antenna outputs it can be switched between (0: none; `Status::antennas` has the unit's), and whether only "the
    /// next" can be asked for.
    pub antennas: u8,
    pub antenna_next_only: bool,
    /// Its power level steps (cycled), and its inputs (switched in turn).
    pub levels: bool,
    pub inputs: u8,
    /// It can be keyed over its link (none of these: the KPA1500 would be).
    pub serial_ptt: bool,
    /// Its readings are this old at most while the link is up (streamed or polled).
    pub fresh: Duration,
    /// The drive it wants for full output and the most it takes (W): the HL2's 5 W against them, in Radios.
    pub drive_full_w: f32,
    pub drive_max_w: f32,
    /// How it's reached: a serial port, the network, or either.
    pub transport: Transport,
    /// A note for the Radios window: the cable, its speed, what keys it.
    pub note: &'static str,
}

/// A band: its name and where it is (Hz). `HAM[i]` is bit `i` of a band mask.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    pub name: &'static str,
    pub lo: f64,
    pub hi: f64,
}

/// The bands, in the order all these amplifiers number them (Elecraft's 00–10 and SPE's 00–11 are these indices).
pub const HAM: &[Band] = &[
    Band { name: "160 m", lo: 1.8e6, hi: 2.0e6 },
    Band { name: "80 m", lo: 3.5e6, hi: 4.0e6 },
    Band { name: "60 m", lo: 5.06e6, hi: 5.45e6 },
    Band { name: "40 m", lo: 7.0e6, hi: 7.3e6 },
    Band { name: "30 m", lo: 10.1e6, hi: 10.15e6 },
    Band { name: "20 m", lo: 14.0e6, hi: 14.35e6 },
    Band { name: "17 m", lo: 18.068e6, hi: 18.168e6 },
    Band { name: "15 m", lo: 21.0e6, hi: 21.45e6 },
    Band { name: "12 m", lo: 24.89e6, hi: 24.99e6 },
    Band { name: "10 m", lo: 28.0e6, hi: 29.7e6 },
    Band { name: "6 m", lo: 50.0e6, hi: 54.0e6 },
    Band { name: "4 m", lo: 70.0e6, hi: 70.5e6 },
];

/// 160 m to 6 m.
pub const HF_6M: u16 = (1 << 11) - 1;

/// The band a frequency is on (its `HAM` index).
pub fn band_of(hz: f64) -> Option<usize> {
    HAM.iter().position(|b| hz >= b.lo && hz <= b.hi)
}

/// A band mask by name: "20 m", "60/40 m" (one setting covering both); "" for none.
pub fn bands_name(mask: u16) -> String {
    let names: Vec<&str> = HAM
        .iter()
        .enumerate()
        .filter(|(i, _)| mask & (1 << i) != 0)
        .map(|(_, b)| b.name.trim_end_matches(" m"))
        .collect();
    if names.is_empty() { String::new() } else { format!("{} m", names.join("/")) }
}

/// The lowest band in a mask.
pub fn first_band(mask: u16) -> Option<usize> {
    (mask != 0).then(|| mask.trailing_zeros() as usize)
}

/// The settings: which family, its serial port (as the system names it: `/dev/ttyUSB0`, `COM3`) and speed (0: the
/// family's own, or found), whether its band follows the transmit frequency, whether it's switched on with the link (the
/// radio taken) and off when the radio is let go, and whether transmitting waits while it's in line on another band.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Config {
    pub kind: Kind,
    pub port: String,
    pub baud: u32,
    pub follow: bool,
    pub auto_power: bool,
    pub guard: bool,
}

/// Where the link stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Link {
    /// Opening the port (or waiting to try it again: `Status::error` says why).
    #[default]
    Opening,
    /// The port is open; the amplifier hasn't answered (off, or another cable).
    NoAnswer,
    /// The amplifier answers.
    Up,
}

/// Its state, in the words common to all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    /// Not known yet.
    #[default]
    Unknown,
    Starting,
    /// Bypassed: the radio's signal goes straight through.
    Standby,
    /// In line: it amplifies when keyed.
    Operate,
    Transmitting,
    /// Its tuner tuning.
    Tuning,
    /// In its own menus (or a service mode).
    Menu,
    SwitchingOff,
    Cooling,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Unknown => "",
            State::Starting => "starting",
            State::Standby => "standby",
            State::Operate => "operate",
            State::Transmitting => "transmitting",
            State::Tuning => "tuning",
            State::Menu => "menu",
            State::SwitchingOff => "switching off",
            State::Cooling => "cooling",
        }
    }

    /// Ready for a command that changes something (standby or operate).
    pub fn ready(self) -> bool {
        matches!(self, State::Standby | State::Operate)
    }
}

/// Its tuner's mode (a fitted tuner).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Atu {
    /// None fitted (or not known).
    #[default]
    None,
    Auto,
    Manual,
    Bypass,
    /// Fitted; its mode isn't settable or not known.
    Fitted,
}

impl Atu {
    pub fn name(self) -> &'static str {
        match self {
            Atu::None => "",
            Atu::Auto => "auto",
            Atu::Manual => "manual",
            Atu::Bypass => "bypass",
            Atu::Fitted => "fitted",
        }
    }
}

/// What's known of the amplifier. Readings are 0 where not known or not sent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub kind: Kind,
    pub port: String,
    /// The serial speed in use (found, where it's looked for).
    pub baud: u32,
    pub link: Link,
    /// Why the port can't be used ("" none).
    pub error: String,
    pub model: String,
    pub firmware: String,
    pub serial: String,
    pub state: State,
    /// Its own word for the state where it says more ("system menu"); "" the common one.
    pub state_name: String,
    /// The band it's set to (`HAM` bits: one setting may cover two; 0 not known), and its edges if it gives them (kHz).
    pub band: u16,
    pub band_lo_khz: u16,
    pub band_hi_khz: u16,
    pub fwd_w: f32,
    pub rev_w: f32,
    pub swr: f32,
    pub swr_atu: f32,
    pub drive_w: f32,
    /// Its PA's temperature (°C, or °F where `temp_f_maybe`: SPE's are as the amplifier is set, the unit not sent), and
    /// up to two more sensors (SPE 2K-FA: the lower heat sink, the combiner).
    pub temp_c: f32,
    pub temp2_c: f32,
    pub temp3_c: f32,
    pub temp_unit_unknown: bool,
    pub supply_v: f32,
    pub hv_v: f32,
    pub drain_a: f32,
    pub diss_w: f32,
    pub dc_in_w: f32,
    pub vcc5_v: f32,
    pub vcc26_v: f32,
    pub carrier_khz: u32,
    pub op_time_s: u32,
    pub fan: u8,
    /// A fault it reports (its protection acting: "" none; everything it reports is shown, as its own display does),
    /// its code as it sends it, and any detail (a parameter, a reading).
    pub fault: String,
    pub fault_code: String,
    pub fault_detail: String,
    /// A warning or notice it reports, no fault (ACOM's CAT error, an SPE's warnings: "" none), and its code: shown,
    /// with nothing to clear.
    pub warning: String,
    pub warning_code: String,
    /// Faults it has on record (ACOM: hard faults).
    pub hard_faults: u32,
    /// The antenna in use (0 none or not known) of the unit's `antennas`.
    pub antenna: u8,
    pub antennas: u8,
    pub atu: Atu,
    /// Its power level ("MAX", "MID", "LOW"; "" none) and the input in use (0 none).
    pub level: String,
    pub input: u8,
    /// Its input attenuator in, and why it went in ("" not known).
    pub attenuator: bool,
    pub atten_reason: String,
    /// The model's meter limits (W, °C; 0 not known): its rated output and the most it should give, the reflected power
    /// it's rated to take and the most, and where its temperature is a warning.
    pub rated_w: f32,
    pub max_w: f32,
    pub rev_rated_w: f32,
    pub rev_max_w: f32,
    pub hot_c: f32,
    /// Band following: on, the band wanted for the transmit frequency (None: none, as when the frequency is on none of
    /// its bands or a transverter is in use), and a note when it didn't follow.
    pub follow: bool,
    pub want: Option<usize>,
    pub note: String,
    /// Switching it on now.
    pub powering: bool,
    /// Frames (replies) received.
    pub frames: u64,
}

impl Status {
    /// As the transmitter sees it (None unless answering, its state known).
    pub fn now(&self, at: Instant, guard: bool) -> Option<AmpNow> {
        (self.link == Link::Up && self.state != State::Unknown).then(|| {
            let swr = (self.fwd_w >= 1.0 && self.swr >= 1.0).then_some(self.swr);
            let caps = self.kind.caps();
            // (no reflected reading: from the output and the SWR)
            let rev_w = if caps.readings.contains(&Reading::Rev) {
                self.rev_w
            } else {
                swr.map_or(0.0, |s| {
                    let g = (s - 1.0) / (s + 1.0);
                    self.fwd_w * g * g
                })
            };
            AmpNow {
                at,
                fresh: caps.fresh,
                model: self.model.clone(),
                state: self.state,
                band: self.band,
                fwd_w: self.fwd_w,
                rev_w,
                swr,
                drive_w: self.drive_w,
                temp_c: if self.temp_unit_unknown { 0.0 } else { self.temp_c },
                moving: self.follow && self.want.is_some_and(|b| self.band & (1 << b) == 0),
                guard: guard && caps.guard,
                standby: caps.standby,
            }
        })
    }
}

/// The amplifier as the transmitter sees it, from its latest status (None: no link, or not answering). While it
/// transmits (in operate, keyed) its readings are the power and SWR at the antenna, where the radio's bridge sees only
/// its input; in standby it's bypassed and the radio's own readings are the antenna's. Its state and band guard keying:
/// in line on another band than the radio's, transmitting is refused (where the family offers it).
#[derive(Clone, Debug, PartialEq)]
pub struct AmpNow {
    pub at: Instant,
    pub fresh: Duration,
    pub model: String,
    pub state: State,
    /// Its band (`HAM` bits; 0: not known).
    pub band: u16,
    pub fwd_w: f32,
    pub rev_w: f32,
    /// None: too little power to tell.
    pub swr: Option<f32>,
    pub drive_w: f32,
    /// Its temperature (°C; 0: not known).
    pub temp_c: f32,
    /// Moving to the radio's band now (band following).
    pub moving: bool,
    /// Transmitting waits while it's in line on another band (the setting, where offered).
    pub guard: bool,
    /// Standby can be asked of it over the link (`Caps::standby`).
    pub standby: bool,
}

pub type Shared = Arc<Mutex<Option<AmpNow>>>;

impl AmpNow {
    pub fn fresh(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.at) < self.fresh
    }

    /// Transmitting, its readings fresh: they stand for the antenna's.
    pub fn reading(&self, now: Instant) -> Option<&AmpNow> {
        (self.state == State::Transmitting && self.fresh(now)).then_some(self)
    }

    /// Why keying at `freq_hz` must wait: in line (operate) and not on that frequency's band (another band, its band
    /// not known, or a frequency it has no band for). In standby it's bypassed: nothing to wait for.
    pub fn refusal(&self, freq_hz: f64) -> Option<String> {
        if !self.guard || !matches!(self.state, State::Operate | State::Transmitting) {
            return None;
        }
        let mhz = freq_hz / 1e6;
        let Some(b) = band_of(freq_hz) else {
            return Some(format!(
                "the {} is in operate, but has no band for {mhz:.3} MHz: put it in standby",
                self.model
            ));
        };
        if self.band & (1 << b) != 0 {
            return None;
        }
        let name = HAM[b].name;
        Some(match (self.band, self.moving) {
            (0, true) => format!("the {} reports no band: asked for {name}", self.model),
            (_, true) => format!("the {} is moving to {name}", self.model),
            (0, _) => format!("the {} is in operate, its band not known yet", self.model),
            (have, _) => format!(
                "the {} is on {}, not {name} ({mhz:.3} MHz): set its band, or put it in standby",
                self.model,
                bands_name(have)
            ),
        })
    }
}

/// What the operator can do to the amplifier. Keying isn't among them: the radio's PTT output keys it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// In line: it amplifies when keyed.
    Operate,
    /// Bypassed: the radio's signal goes straight through.
    Standby,
    /// Switched on (`Caps::power_on`).
    PowerOn,
    /// Its own switch-off (and cooling, if it's warm).
    PowerOff,
    ClearFaults,
    /// An antenna output (0: the next).
    Antenna(u8),
    /// Its tuner's mode.
    AtuMode(Atu),
    /// Its next power level.
    Level,
    /// Its next input.
    Input,
}

impl Command {
    pub fn name(self) -> String {
        match self {
            Command::Operate => "operate".into(),
            Command::Standby => "standby".into(),
            Command::PowerOff => "switch off".into(),
            Command::PowerOn => "switch on".into(),
            Command::ClearFaults => "clear faults".into(),
            Command::Antenna(0) => "next antenna".into(),
            Command::Antenna(n) => format!("antenna {n}"),
            Command::AtuMode(m) => format!("tuner {}", m.name()),
            Command::Level => "next power level".into(),
            Command::Input => "next input".into(),
        }
    }
}

/// Whether a command may go now, and why not: only what the family can do; never while transmitting (the radio keyed
/// or the amplifier saying so: its relays would switch under power); and only from the states it makes sense in.
pub fn check(st: &Status, c: Command, keyed: bool) -> Result<(), String> {
    let caps = st.kind.caps();
    let can = match c {
        Command::PowerOn => caps.power_on != PowerOn::None,
        Command::PowerOff => caps.power_off,
        Command::ClearFaults => caps.fault_clear,
        Command::Antenna(n) => {
            caps.antennas > 0 && st.antennas > 0 && (n == 0 || (!caps.antenna_next_only && n <= st.antennas))
        }
        Command::AtuMode(m) => {
            caps.atu_modes
                && !matches!(st.atu, Atu::None)
                && (matches!(m, Atu::Auto | Atu::Bypass) || (m == Atu::Manual && caps.atu_manual))
        }
        Command::Level => caps.levels,
        Command::Input => caps.inputs > 1,
        Command::Operate | Command::Standby => caps.standby,
    };
    if !can {
        return Err(format!(
            "the {} can't {} over its link",
            if st.model.is_empty() { caps.family } else { &st.model },
            c.name()
        ));
    }
    if c == Command::PowerOn {
        return match st.link {
            Link::Up => Err("it's on already".into()),
            _ if st.powering => Err("it's being switched on".into()),
            Link::Opening if st.error.is_empty() => Err("its serial port isn't open yet".into()),
            Link::Opening => Err(format!("its serial port can't be opened: {}", st.error)),
            Link::NoAnswer => Ok(()),
        };
    }
    if st.link != Link::Up {
        return Err("the amplifier doesn't answer".into());
    }
    if keyed || matches!(st.state, State::Transmitting | State::Tuning) {
        return Err(if st.state == State::Tuning {
            "not while it's tuning".into()
        } else {
            "not while transmitting".into()
        });
    }
    let shown = if st.state_name.is_empty() { st.state.name() } else { &st.state_name };
    match (c, st.state) {
        (_, State::Unknown) => Err("its state isn't known yet".into()),
        (Command::PowerOff, State::SwitchingOff | State::Cooling) => Err("it's switching off already".into()),
        (Command::PowerOff | Command::ClearFaults, _) => Ok(()),
        (_, s) if s.ready() => Ok(()),
        _ => Err(format!("not while it's {shown}")),
    }
}

/// A family's protocol, without the port: bytes in, frames out, time passed in.
pub trait Driver: Send {
    fn st(&self) -> &Status;
    fn st_mut(&mut self) -> &mut Status;
    /// The first frames once the port is open (or its speed changed).
    fn start(&mut self, now: Instant) -> Vec<Vec<u8>>;
    /// Bytes from it: what's answered (acknowledgements, the next poll).
    fn on_bytes(&mut self, data: &[u8], now: Instant) -> Vec<Vec<u8>>;
    /// Time passing (the radio as it is: a command held back goes only while unkeyed): polls, and the link dropped
    /// after silence (asked again).
    fn tick(&mut self, now: Instant, tx: TxView) -> Vec<Vec<u8>>;
    /// A command's frames (`check` passed; switching on by the port's lines is the link's, not a frame).
    fn command(&mut self, c: Command, now: Instant) -> Result<Vec<Vec<u8>>, String>;
    /// Frames that move its band toward band `b` (`HAM` index) for the frequency `hz` (one step, where it only steps).
    fn band_to(&mut self, b: usize, hz: f64, now: Instant) -> Vec<Vec<u8>>;
    /// While it's being switched on: asked whether it's there yet (every half second).
    fn hello(&mut self, _now: Instant) -> Vec<Vec<u8>> {
        vec![]
    }
    /// Letting go: frames that leave it as it was found (ACOM: its telemetry off).
    fn stop(&mut self) -> Vec<Vec<u8>> {
        vec![]
    }
    /// A test of the port: nothing that changes the amplifier is sent (ACOM: its telemetry stays as it was).
    fn probing(&mut self) {}
    /// It has said what it is (a test can end).
    fn identified(&self) -> bool {
        !self.st().model.is_empty() && self.st().link == Link::Up
    }
    /// It sends its status unasked (ACOM): so its status arriving doesn't show it hears us, and its link is checked by
    /// a request it must answer (`hello`). One polled stops answering when it stops hearing.
    fn streams(&self) -> bool {
        false
    }
}

/// A command (Operate, Standby) not shown taken in this long: said, and the link checked.
pub const TAKE_WAIT: Duration = Duration::from_secs(3);
/// A request it must answer (who it is) unanswered this long, its status still coming: not listening (stale).
pub const PROBE_WAIT: Duration = Duration::from_secs(2);
/// A command not taken is said for this long (the link fine).
pub const NOTE_FOR: Duration = Duration::from_secs(60);
/// Asked again this often while it isn't listening.
pub const REPROBE: Duration = Duration::from_secs(5);
/// Its status coming without its saying what it is for this long: asked.
pub const UNIDENT_WAIT: Duration = Duration::from_secs(10);

/// The transmitter as band following sees it.
#[derive(Clone, Copy, Debug, Default)]
pub struct TxView {
    pub freq_hz: f64,
    pub keyed: bool,
    pub transverter: bool,
}

/// Standby for a tune is asked again after this, if it hasn't gone.
const BYPASS_ASK: Duration = Duration::from_millis(1000);

/// The frequency must rest on a band this long before the amplifier is moved to it.
pub const SETTLE: Duration = Duration::from_millis(300);
/// The amplifier's answer to a band command is waited for this long; it's asked again once, then a note says so.
pub const BAND_WAIT: Duration = Duration::from_millis(1500);
const BAND_TRIES: u32 = 2;
/// A family that steps its band: the next step this long after the band moved.
const STEP_GAP: Duration = Duration::from_millis(300);

/// A driver with band following: what the link runs.
pub struct Session {
    pub d: Box<dyn Driver>,
    /// The band the frequency is on and since when.
    rest: Option<(usize, Instant)>,
    /// The band command last sent: the band wanted, when, how many times, and the band it was on then.
    sent: Option<(usize, Instant, u32, u16)>,
    /// A command it should show it took (Operate, Standby), and when it was sent.
    asked: Option<(Command, Instant)>,
    /// Its link checked (a request it must answer, sent then); its status coming without its saying what it is, since.
    probing: Option<Instant>,
    unident: Option<Instant>,
    /// Not listening (an amplifier that streams its status, seen on a 700S for minutes: our frames ignored, its status
    /// unchanging, keyed or not): its status is old news, published as not known (not trusted for the power, SWR
    /// or band); what's wrong, for the panel.
    stale: bool,
    note: String,
    /// When a command not taken was said (the note goes after NOTE_FOR, the link fine).
    note_at: Option<Instant>,
}

impl Session {
    pub fn new(d: Box<dyn Driver>) -> Session {
        Session {
            d,
            rest: None,
            sent: None,
            asked: None,
            probing: None,
            unident: None,
            stale: false,
            note: String::new(),
            note_at: None,
        }
    }

    /// Its status as published: its own, with what the link watch says (a command not taken; not listening, its state
    /// then not known).
    pub fn view(&self) -> Status {
        let mut s = self.d.st().clone();
        if !self.note.is_empty() {
            s.note = self.note.clone();
        }
        if self.stale {
            s.state = State::Unknown;
            s.state_name = "not listening".into();
        }
        s
    }

    /// Whether a command shows taken.
    fn taken(&self, c: Command) -> bool {
        match c {
            Command::Operate => matches!(self.d.st().state, State::Operate | State::Transmitting),
            Command::Standby => self.d.st().state == State::Standby,
            _ => true,
        }
    }

    /// The link watched: a command not taken said (and, one that streams, its link checked); one that streams but
    /// doesn't answer a request is not listening.
    fn watch(&mut self, now: Instant) -> Vec<Vec<u8>> {
        if self.d.st().link != Link::Up {
            (self.asked, self.probing, self.unident, self.stale) = (None, None, None, false);
            self.note.clear();
            return vec![];
        }
        let port = self.d.st().port.clone();
        let mut check_now = false;
        if let Some((c, at)) = self.asked {
            if self.taken(c) {
                self.asked = None;
                if !self.stale {
                    self.note.clear();
                }
            } else if now.duration_since(at) >= TAKE_WAIT {
                self.asked = None;
                self.note =
                    format!("the amplifier didn't take {} ({} s after it was sent)", c.name(), TAKE_WAIT.as_secs());
                self.note_at = Some(now);
                tracing::warn!("amplifier on {port}: {}", self.note);
                check_now = self.d.streams() && self.probing.is_none();
            }
        }
        if !self.stale && self.asked.is_none() && self.note_at.is_some_and(|t| now.duration_since(t) >= NOTE_FOR) {
            self.note.clear();
            self.note_at = None;
        }
        if !self.d.streams() {
            return vec![];
        }
        if self.d.identified() && !check_now {
            if self.stale {
                tracing::info!("amplifier on {port}: listening again");
                self.note.clear();
            }
            (self.probing, self.unident, self.stale) = (None, None, false);
            return vec![];
        }
        let since = *self.unident.get_or_insert(now);
        match self.probing {
            _ if check_now => self.probe(now),
            None if now.duration_since(since) >= UNIDENT_WAIT => self.probe(now),
            Some(p) => {
                if now.duration_since(p) >= PROBE_WAIT && !self.stale {
                    self.stale = true;
                    self.note = "the amplifier isn't listening: no answer to a request while its status keeps coming (not trusted); check its serial lead".into();
                    tracing::warn!("amplifier on {port}: {}", self.note);
                }
                if now.duration_since(p) >= REPROBE { self.probe(now) } else { vec![] }
            }
            None => vec![],
        }
    }

    /// A request it must answer (who it is), its identity cleared until it does.
    fn probe(&mut self, now: Instant) -> Vec<Vec<u8>> {
        let f = self.d.hello(now);
        if !f.is_empty() {
            let st = self.d.st_mut();
            st.model.clear();
            st.firmware.clear();
            self.probing = Some(now);
            self.unident.get_or_insert(now);
        }
        f
    }

    pub fn st(&self) -> &Status {
        self.d.st()
    }

    pub fn start(&mut self, now: Instant) -> Vec<Vec<u8>> {
        self.d.start(now)
    }

    pub fn on_bytes(&mut self, data: &[u8], now: Instant) -> Vec<Vec<u8>> {
        self.d.on_bytes(data, now)
    }

    /// A command's frames (`check` first).
    pub fn command(&mut self, c: Command, tx: TxView, now: Instant) -> Result<Vec<Vec<u8>>, String> {
        check(self.d.st(), c, tx.keyed)?;
        let f = self.d.command(c, now)?;
        if matches!(c, Command::Operate | Command::Standby) {
            self.asked = Some((c, now));
        }
        Ok(f)
    }

    /// Time passing: the driver's polls; its band moved to the transmit frequency's.
    pub fn tick(&mut self, now: Instant, tx: TxView) -> Vec<Vec<u8>> {
        let mut out = self.d.tick(now, tx);
        if self.d.st().link == Link::Up {
            out.extend(self.follow(now, tx));
        } else {
            (self.rest, self.sent) = (None, None);
        }
        out.extend(self.watch(now));
        out
    }

    fn follow(&mut self, now: Instant, tx: TxView) -> Vec<Vec<u8>> {
        let caps = self.d.st().kind.caps();
        let st = self.d.st_mut();
        let want = if !st.follow || tx.transverter || !caps.band_set {
            None
        } else {
            band_of(tx.freq_hz).filter(|&b| caps.bands & (1 << b) != 0)
        };
        st.want = want;
        let Some(b) = want else {
            (self.rest, self.sent) = (None, None);
            st.note.clear();
            return vec![];
        };
        match self.rest {
            Some((r, _)) if r == b => {}
            _ => {
                self.rest = Some((b, now));
                self.sent = None;
                st.note.clear();
            }
        }
        let settled = self.rest.is_some_and(|(_, t)| now.duration_since(t) >= SETTLE);
        // Never under power: the radio keyed, or the amplifier transmitting; and only in standby or operate. (One
        // reporting no band is asked too: an ACOM 700S driven off its bands, its clock lost, reported none after, its
        // own display still on 20 m, and keying waited on it for good.)
        if !settled || tx.keyed || !st.state.ready() {
            return vec![];
        }
        if st.band & (1 << b) != 0 {
            self.sent = None;
            st.note.clear();
            return vec![];
        }
        match self.sent {
            // (it moved, not there yet: a family that steps takes the next step)
            Some((w, t, _, from)) if w == b && from != st.band => {
                if now.duration_since(t) < STEP_GAP {
                    return vec![];
                }
                self.sent = Some((b, now, 1, st.band));
            }
            Some((w, t, n, from)) if w == b => {
                if now.duration_since(t) < BAND_WAIT {
                    return vec![];
                }
                if n >= BAND_TRIES {
                    if st.note.is_empty() {
                        let on = if st.band == 0 {
                            "reported no band".to_string()
                        } else {
                            format!("stayed on {}", bands_name(st.band))
                        };
                        st.note = format!("the amplifier {on} when asked for {}", HAM[b].name);
                        tracing::warn!("{} on {}: {}", st.model, st.port, st.note);
                    }
                    return vec![];
                }
                self.sent = Some((b, now, n + 1, from));
            }
            _ => self.sent = Some((b, now, 1, st.band)),
        }
        tracing::info!("{} on {}: band {} (from {})", st.model, st.port, HAM[b].name, bands_name(st.band));
        self.d.band_to(b, tx.freq_hz, now)
    }
}

/// The serial ports the system has: the name to open, and what it is (a USB adapter's maker and product, if it
/// says). On Linux a port with a stable name (`/dev/serial/by-id/...`, kept across reboots and replugging, where
/// `/dev/ttyUSB0` can become `ttyUSB1`) is listed by that; on macOS only the `/dev/cu.*` side of each device (its
/// `/dev/tty.*` twin waits for a carrier); on Windows `COM3` and the like.
#[derive(Clone, Debug, serde::Serialize)]
pub struct PortInfo {
    pub name: String,
    pub description: String,
}

pub fn ports() -> Result<Vec<PortInfo>, String> {
    let by_id = stable_names();
    let mut l: Vec<PortInfo> = serialport::available_ports()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|p| !(cfg!(target_os = "macos") && p.port_name.starts_with("/dev/tty.")))
        .map(|p| {
            let mut description = match p.port_type {
                serialport::SerialPortType::UsbPort(u) => {
                    let s = [u.manufacturer, u.product].into_iter().flatten().collect::<Vec<_>>().join(" ");
                    if s.is_empty() { format!("USB {:04x}:{:04x}", u.vid, u.pid) } else { s }
                }
                serialport::SerialPortType::BluetoothPort => "Bluetooth".into(),
                serialport::SerialPortType::PciPort => "built in".into(),
                serialport::SerialPortType::Unknown => String::new(),
            };
            let name = match by_id.iter().find(|(_, dev)| *dev == p.port_name) {
                Some((stable, _)) => {
                    description = if description.is_empty() {
                        p.port_name.clone()
                    } else {
                        format!("{description} ({})", p.port_name)
                    };
                    stable.clone()
                }
                None => p.port_name,
            };
            PortInfo { name, description }
        })
        .collect();
    l.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(l)
}

/// Linux's stable names for serial devices: (`/dev/serial/by-id/...`, the device it points at).
fn stable_names() -> Vec<(String, String)> {
    let Ok(dir) = std::fs::read_dir("/dev/serial/by-id") else {
        return vec![];
    };
    dir.flatten()
        .filter_map(|e| {
            let dev = std::fs::canonicalize(e.path()).ok()?;
            Some((e.path().to_string_lossy().into_owned(), dev.to_string_lossy().into_owned()))
        })
        .collect()
}

type Port = Box<dyn serialport::SerialPort>;

fn open(kind: Kind, port: &str, baud: u32) -> Result<Port, String> {
    #[cfg(all(test, unix))]
    if let Some(p) = sim::open(port, baud) {
        return Ok(p);
    }
    match kind.caps().transport {
        Transport::SerialOrTcp(dp) if !net::looks_serial(port) => return net::tcp(port, dp),
        Transport::Http(dp) => return net::http(port, dp),
        _ => {}
    }
    let mut p = serialport::new(port, baud)
        .data_bits(serialport::DataBits::Eight)
        .parity(serialport::Parity::None)
        .stop_bits(serialport::StopBits::One)
        .flow_control(serialport::FlowControl::None)
        .timeout(Duration::from_millis(20))
        .open()
        .map_err(|e| match e.kind() {
            serialport::ErrorKind::NoDevice => format!("{port}: no such port, or it's in use"),
            serialport::ErrorKind::Io(ErrorKind::PermissionDenied) => {
                format!("{port}: permission denied (on Linux, the server's user needs to be in the dialout group)")
            }
            _ => format!("{port}: {e}"),
        })?;
    // (DTR and RTS low: an ACOM's power-on input, an SPE's power cable)
    let _ = power_lines(&mut p, false);
    Ok(p)
}

/// The power-on lines raised (both: one alone doesn't switch an ACOM on).
fn power_lines(port: &mut Port, on: bool) -> serialport::Result<()> {
    port.write_data_terminal_ready(on)?;
    port.write_request_to_send(on)
}

/// The speeds to try: the one set, or (0) the family's in turn where it finds its speed, else its default.
fn bauds(kind: Kind, port: &str, baud: u32) -> Vec<u32> {
    let caps = kind.caps();
    if caps.transport.is_net(port) {
        vec![0]
    } else if baud != 0 {
        vec![baud]
    } else if caps.baud_auto {
        // (the default first: an amplifier fresh from a firmware load is on it)
        std::iter::once(caps.default_baud)
            .chain(caps.bauds.iter().copied().filter(|&b| b != caps.default_baud))
            .collect()
    } else {
        vec![caps.default_baud]
    }
}

/// What a test of a port found: the amplifier's model, firmware, serial number, the speed it answered at, and its
/// state and band if it said.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Probe {
    pub model: String,
    pub firmware: String,
    pub serial: String,
    pub baud: u32,
    pub mode: String,
    pub band: String,
}

/// How long a test waits at each speed.
const PROBE_PER_BAUD: Duration = Duration::from_millis(700);

/// Test a port: open it, ask what's there as the family asks (nothing that changes the amplifier), at each speed to
/// try, and wait up to `wait` in all. The error says what went wrong in words for the page.
pub fn probe(kind: Kind, port: &str, baud: u32, wait: Duration) -> Result<Probe, String> {
    let speeds = bauds(kind, port, baud);
    let per = if speeds.len() > 1 { PROBE_PER_BAUD } else { wait };
    let t0 = Instant::now();
    let mut p = open(kind, port, speeds[0])?;
    let mut frames = 0;
    let mut buf = [0u8; 256];
    for &b in &speeds {
        if t0.elapsed() >= wait.max(per * speeds.len() as u32) {
            break;
        }
        p.set_baud_rate(b).map_err(|e| format!("{port}: {e}"))?;
        let _ = p.clear(serialport::ClearBuffer::All);
        let start = Instant::now();
        let mut d = kind.driver(port, start);
        d.probing();
        p.write_all(&d.start(start).concat()).map_err(|e| format!("{port}: {e}"))?;
        let mut done_at: Option<Instant> = None;
        while start.elapsed() < per {
            let n = match p.read(&mut buf) {
                Ok(n) => n,
                Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted) => 0,
                Err(e) => return Err(format!("{port}: {e}")),
            };
            let now = Instant::now();
            let out = d.on_bytes(&buf[..n], now);
            let out2 = d.tick(now, TxView::default());
            p.write_all(&[out, out2].concat().concat()).map_err(|e| format!("{port}: {e}"))?;
            if d.identified() {
                // a moment more for its state
                let until = *done_at.get_or_insert(now + Duration::from_millis(500));
                if d.st().state != State::Unknown || now >= until {
                    let st = d.st();
                    return Ok(Probe {
                        model: st.model.clone(),
                        firmware: st.firmware.clone(),
                        serial: st.serial.clone(),
                        baud: b,
                        mode: if st.state_name.is_empty() { st.state.name().into() } else { st.state_name.clone() },
                        band: bands_name(st.band),
                    });
                }
            }
        }
        frames += d.st().frames;
    }
    let caps = kind.caps();
    Err(if frames > 0 {
        format!("{port}: something answers, but not as {} {} does", caps.maker, caps.family)
    } else {
        if kind.caps().transport.is_net(port) {
            format!("{port}: no answer (is the amplifier on, at that address?)")
        } else {
            format!("{port}: no answer (is the amplifier on, and the cable on its PC port, at the speed it's set to?)")
        }
    })
}

/// A radio's amplifier link: off, or a thread on its port.
pub struct Amp {
    tx: Arc<Mutex<TxStatus>>,
    amp: Shared,
    status: Arc<Mutex<Option<Status>>>,
    run: Mutex<Option<Runner>>,
}

struct Runner {
    /// The settings in force: band following, auto power and the guard change in place (the family, port and speed
    /// are the thread's own).
    cfg: Arc<Mutex<Config>>,
    key: (Kind, String, u32),
    stop: Arc<AtomicBool>,
    /// Stopping because the radio is let go: auto power switches the amplifier off.
    release: Arc<AtomicBool>,
    cmds: crossbeam_channel::Sender<Command>,
    thread: JoinHandle<()>,
}

impl Runner {
    fn end(self, release: bool) {
        self.release.store(release, Ordering::SeqCst);
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.thread.join();
    }
}

impl Amp {
    pub fn new(tx: Arc<Mutex<TxStatus>>, amp: Shared) -> Amp {
        Amp { tx, amp, status: Default::default(), run: Mutex::new(None) }
    }

    /// The settings: on a port (another family, port or speed starts the link again; band following, auto power and
    /// the guard change in place, the amplifier left as it is), or off (left as it is too: only letting the radio go
    /// switches it off).
    pub fn set(&self, cfg: Option<Config>) {
        let mut run = self.run.lock();
        if let (Some(r), Some(c)) = (run.as_ref(), cfg.as_ref())
            && r.key == (c.kind, c.port.clone(), c.baud)
        {
            *r.cfg.lock() = c.clone();
            return;
        }
        if let Some(r) = run.take() {
            r.end(false);
        }
        *self.status.lock() = None;
        *self.amp.lock() = None;
        let Some(cfg) = cfg else { return };
        let stop = Arc::new(AtomicBool::new(false));
        let release = Arc::new(AtomicBool::new(false));
        let shared_cfg = Arc::new(Mutex::new(cfg.clone()));
        let (cmds, rx) = crossbeam_channel::unbounded();
        let link = LinkCtx {
            cfg: shared_cfg.clone(),
            stop: stop.clone(),
            release: release.clone(),
            shared: self.status.clone(),
            amp: self.amp.clone(),
            tx: self.tx.clone(),
            cmds: rx,
        };
        match std::thread::Builder::new().name("amp".into()).spawn(move || run_port(link)) {
            Ok(thread) => {
                *run =
                    Some(Runner { cfg: shared_cfg, key: (cfg.kind, cfg.port, cfg.baud), stop, release, cmds, thread })
            }
            Err(e) => tracing::warn!("amplifier: no thread: {e}"),
        }
    }

    /// The radio is let go (or the server stops): the link ends, and with auto power the amplifier is switched off.
    pub fn release(&self) {
        if let Some(r) = self.run.lock().take() {
            r.end(true);
        }
        *self.status.lock() = None;
        *self.amp.lock() = None;
    }

    /// A command: refused (and why) unless it can go now; else done by the link's thread.
    pub fn command(&self, c: Command) -> Result<(), String> {
        let run = self.run.lock();
        let r = run.as_ref().ok_or("no amplifier link is set for this radio")?;
        let st = self.status.lock().clone().unwrap_or_else(|| Status { kind: r.key.0, ..Default::default() });
        check(&st, c, self.tx.lock().keyed)?;
        r.cmds.send(c).map_err(|_| "the amplifier's link has stopped".to_string())?;
        tracing::info!("amplifier on {}: {}", r.key.1, c.name());
        Ok(())
    }

    /// Where it stands; None while off.
    pub fn status(&self) -> Option<Status> {
        self.status.lock().clone()
    }
}

impl Drop for Amp {
    fn drop(&mut self) {
        self.release();
    }
}

/// Frames to the amplifier at least this far apart.
const GAP: Duration = Duration::from_millis(20);
/// Auto power: an amplifier that hasn't answered this long after the port opened is switched on.
pub const AUTO_ON_AFTER: Duration = Duration::from_millis(1500);
/// How long switching on is waited for at most (the lines held that long, at most), and how often it's asked
/// meanwhile.
pub const POWER_ON_HOLD: Duration = Duration::from_secs(5);
const POWER_ON_WAIT: Duration = Duration::from_secs(12);
const POWER_ON_ASK: Duration = Duration::from_millis(500);
/// Finding the speed: the next one tried after this long without an answer.
const BAUD_TRY: Duration = Duration::from_millis(1500);

/// What the link's thread has.
struct LinkCtx {
    cfg: Arc<Mutex<Config>>,
    stop: Arc<AtomicBool>,
    release: Arc<AtomicBool>,
    shared: Arc<Mutex<Option<Status>>>,
    amp: Shared,
    tx: Arc<Mutex<TxStatus>>,
    cmds: crossbeam_channel::Receiver<Command>,
}

fn run_port(l: LinkCtx) {
    let (kind, name, baud) = {
        let c = l.cfg.lock();
        (c.kind, c.port.clone(), c.baud)
    };
    let caps = kind.caps();
    let blank = |l: &LinkCtx, error: String| {
        let c = l.cfg.lock();
        Status { kind, port: c.port.clone(), follow: c.follow, error, ..Default::default() }
    };
    {
        let c = l.cfg.lock();
        tracing::info!(
            "{} {} on {name}: band following {}, auto power {}",
            caps.maker,
            caps.family,
            if c.follow { "on" } else { "off" },
            if c.auto_power { "on" } else { "off" }
        );
    }
    let publish = |s: Status| {
        // (a new reply: the reading from it; the link gone, none)
        let mut r = l.amp.lock();
        if s.link != Link::Up {
            *r = None;
        } else if s.frames != l.shared.lock().as_ref().map_or(0, |o| o.frames) {
            *r = s.now(Instant::now(), l.cfg.lock().guard);
        }
        drop(r);
        *l.shared.lock() = Some(s);
    };
    let speeds = bauds(kind, &name, baud);
    // The speed it last answered at (tried first after a dropped link).
    let mut speed_i = 0usize;
    // Auto power switches it on once per link (taking the radio), not again if it's switched off meanwhile; or when
    // auto power is turned on while the link runs.
    let mut auto_on = l.cfg.lock().auto_power;
    while !l.stop.load(Ordering::SeqCst) {
        publish(blank(&l, String::new()));
        let mut port = match open(kind, &name, speeds[speed_i]) {
            Ok(p) => p,
            Err(e) => {
                tracing::debug!("amplifier on {name}: {e}");
                publish(blank(&l, e));
                sleep_unless(&l.stop, Duration::from_secs(3));
                continue;
            }
        };
        let opened_at = Instant::now();
        let mut s = Session::new(kind.driver(&name, opened_at));
        // The fault and warning codes last logged.
        let mut said = (String::new(), String::new());
        let mut band_said = 0u16;
        // Put in standby here for a tune that bypasses it (to be put in operate again after), and when it was asked.
        let mut bypassed = false;
        let mut bypass_asked: Option<Instant> = None;
        s.d.st_mut().follow = l.cfg.lock().follow;
        s.d.st_mut().baud = speeds[speed_i];
        let mut last = Instant::now() - GAP;
        let mut send = |port: &mut Port, frames: Vec<Vec<u8>>| -> std::io::Result<()> {
            for f in frames {
                let wait = GAP.saturating_sub(last.elapsed());
                if !wait.is_zero() {
                    std::thread::sleep(wait);
                }
                port.write_all(&f)?;
                last = Instant::now();
            }
            Ok(())
        };
        let mut buf = [0u8; 256];
        // Switching on: since when, and when it was last asked whether it's there.
        let mut powering: Option<(Instant, Instant)> = None;
        let mut auto_was = l.cfg.lock().auto_power;
        // Finding its speed: since when this one has been tried.
        let mut speed_since = Instant::now();
        let first = s.start(Instant::now());
        let err = match send(&mut port, first) {
            Err(e) => e,
            Ok(()) => loop {
                let cfg = l.cfg.lock().clone();
                s.d.st_mut().follow = cfg.follow;
                if cfg.auto_power && !auto_was {
                    auto_on = true;
                }
                auto_was = cfg.auto_power;
                if l.stop.load(Ordering::SeqCst) {
                    if caps.power_on == PowerOn::Lines {
                        let _ = power_lines(&mut port, false);
                    }
                    let keyed = l.tx.lock().keyed;
                    if l.release.load(Ordering::SeqCst)
                        && cfg.auto_power
                        && caps.power_off
                        && check(s.st(), Command::PowerOff, keyed).is_ok()
                    {
                        tracing::info!("amplifier on {name}: switched off (auto power: the radio let go)");
                        if let Ok(f) = s.d.command(Command::PowerOff, Instant::now()) {
                            let _ = send(&mut port, f);
                        }
                    }
                    let f = s.d.stop();
                    let _ = send(&mut port, f);
                    let _ = port.flush();
                    tracing::info!("amplifier on {name}: let go");
                    return;
                }
                let now = Instant::now();
                let was = s.st().link;
                let frames = match port.read(&mut buf) {
                    Ok(n) => s.on_bytes(&buf[..n], now),
                    Err(e)
                        if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted) =>
                    {
                        vec![]
                    }
                    Err(e) => break e,
                };
                if let Err(e) = send(&mut port, frames) {
                    break e;
                }
                // Not answering at this speed: the next (finding its speed, never while switching it on).
                if speeds.len() > 1
                    && s.st().link != Link::Up
                    && powering.is_none()
                    && speed_since.elapsed() >= BAUD_TRY
                {
                    speed_i = (speed_i + 1) % speeds.len();
                    speed_since = Instant::now();
                    if let Err(e) = port.set_baud_rate(speeds[speed_i]) {
                        break std::io::Error::other(e.to_string());
                    }
                    let _ = port.clear(serialport::ClearBuffer::Input);
                    s = Session::new(kind.driver(&name, Instant::now()));
                    s.d.st_mut().follow = cfg.follow;
                    s.d.st_mut().baud = speeds[speed_i];
                    let f = s.start(Instant::now());
                    if let Err(e) = send(&mut port, f) {
                        break e;
                    }
                    continue;
                }
                if s.st().link == Link::Up {
                    speed_since = Instant::now();
                }
                let (keyed, bypass) = {
                    let t = l.tx.lock();
                    (t.keyed, t.amp_bypass)
                };
                let mut wanted: Vec<Command> = l.cmds.try_iter().collect();
                // A tune bypassing it: standby (asked again after a moment if it hasn't gone), then operate again
                // after, only if it was put in standby here and is still there.
                if s.st().link == Link::Up && !keyed && caps.standby {
                    let state = s.st().state;
                    if bypass && state == State::Operate && bypass_asked.is_none_or(|t| t.elapsed() >= BYPASS_ASK) {
                        tracing::info!("amplifier on {name}: standby for the antenna tuner's tune");
                        wanted.push(Command::Standby);
                        (bypassed, bypass_asked) = (true, Some(Instant::now()));
                    } else if !bypass && bypassed {
                        if state == State::Standby {
                            tracing::info!("amplifier on {name}: operate again after the tune");
                            wanted.push(Command::Operate);
                        }
                        (bypassed, bypass_asked) = (false, None);
                    }
                }
                if auto_on && powering.is_none() {
                    if s.st().link == Link::Up {
                        auto_on = false;
                    } else if opened_at.elapsed() >= AUTO_ON_AFTER && caps.power_on != PowerOn::None {
                        auto_on = false;
                        tracing::info!("amplifier on {name}: switching on (auto power)");
                        wanted.push(Command::PowerOn);
                    }
                }
                for c in wanted {
                    if let Err(e) = check(s.st(), c, keyed) {
                        tracing::info!("amplifier on {name}: not {}: {e}", c.name());
                        continue;
                    }
                    if c == Command::PowerOn && caps.power_on == PowerOn::Lines {
                        if let Err(e) = power_lines(&mut port, true) {
                            tracing::warn!("amplifier on {name}: its power-on lines: {e}");
                            continue;
                        }
                        let now = Instant::now();
                        powering = Some((now, now - POWER_ON_ASK));
                        s.d.st_mut().powering = true;
                        continue;
                    }
                    match s.command(c, TxView { keyed, ..Default::default() }, Instant::now()) {
                        Ok(f) => {
                            if c == Command::PowerOn {
                                let now = Instant::now();
                                powering = Some((now, now));
                                s.d.st_mut().powering = true;
                            }
                            if let Err(e) = send(&mut port, f) {
                                tracing::warn!("amplifier on {name}: {e}");
                            }
                        }
                        Err(e) => tracing::info!("amplifier on {name}: not {}: {e}", c.name()),
                    }
                }
                if let Some((since, asked)) = powering {
                    let hold = if caps.power_on == PowerOn::Lines { POWER_ON_HOLD } else { POWER_ON_WAIT };
                    if s.st().link == Link::Up || since.elapsed() >= hold {
                        if caps.power_on == PowerOn::Lines {
                            let _ = power_lines(&mut port, false);
                        }
                        powering = None;
                        s.d.st_mut().powering = false;
                        if s.st().link == Link::Up {
                            tracing::info!("amplifier on {name}: switched on in {} ms", since.elapsed().as_millis());
                        } else {
                            tracing::warn!("amplifier on {name}: no answer {} s after switching it on", hold.as_secs());
                        }
                    } else if asked.elapsed() >= POWER_ON_ASK {
                        powering = Some((since, Instant::now()));
                        let f = s.d.hello(Instant::now());
                        if let Err(e) = send(&mut port, f) {
                            break e;
                        }
                    }
                }
                let view = {
                    let t = l.tx.lock();
                    TxView { freq_hz: t.freq_hz, keyed: t.keyed, transverter: !t.transverter.is_empty() }
                };
                let f = s.tick(Instant::now(), view);
                if let Err(e) = send(&mut port, f) {
                    break e;
                }
                if s.st().link != was && s.st().link == Link::Up {
                    let st = s.st();
                    tracing::info!(
                        "amplifier on {name}: answering at {} bit/s ({}, firmware {}, serial {})",
                        st.baud,
                        st.model,
                        st.firmware,
                        st.serial
                    );
                }
                // (and when it goes quiet: with the radio keyed or not, to tell a lead picking up RF from the rest)
                if was == Link::Up && s.st().link != Link::Up {
                    let keyed = if l.tx.lock().keyed { ", the radio keyed" } else { "" };
                    tracing::warn!("amplifier on {name}: stopped answering{keyed}");
                }
                // (each band it reports, as it changes)
                if s.st().link == Link::Up && s.st().band != band_said {
                    band_said = s.st().band;
                    tracing::info!(
                        "amplifier on {name}: reports {}",
                        if band_said == 0 { "no band".to_string() } else { bands_name(band_said) }
                    );
                }
                // (each fault and warning as it comes and goes: the amplifier beeps for some that last a moment)
                let now_said = (s.st().fault_code.clone(), s.st().warning_code.clone());
                if s.st().link == Link::Up && now_said != said {
                    let st = s.st();
                    let keyed = if l.tx.lock().keyed { ", the radio keyed" } else { "" };
                    let say = |what: &str, code: &str, text: &str| {
                        if code.is_empty() { format!("no {what}") } else { format!("{what} {code} ({text})") }
                    };
                    tracing::info!(
                        "amplifier on {name}: {}, {}{keyed}",
                        say("fault", &st.fault_code, &st.fault),
                        say("warning", &st.warning_code, &st.warning)
                    );
                    said = now_said;
                }
                publish(s.view());
            },
        };
        tracing::warn!("amplifier on {name}: {err}");
        publish(blank(&l, err.to_string()));
        sleep_unless(&l.stop, Duration::from_secs(3));
    }
}

fn sleep_unless(stop: &AtomicBool, d: Duration) {
    let end = Instant::now() + d;
    while !stop.load(Ordering::SeqCst) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_are_in_order_and_named() {
        for w in HAM.windows(2) {
            assert!(w[0].hi < w[1].lo);
        }
        assert_eq!(band_of(14.074e6), Some(5));
        assert_eq!(band_of(5.357e6), Some(2));
        assert!(band_of(4.5e6).is_none() && band_of(0.0).is_none() && band_of(27.0e6).is_none());
        assert_eq!(bands_name(1 << 5), "20 m");
        assert_eq!(bands_name(0b1100), "60/40 m");
        assert_eq!(bands_name(0), "");
        assert_eq!(first_band(0b1100), Some(2));
    }

    #[test]
    fn every_family_is_declared_once() {
        for k in KINDS {
            assert_eq!(Kind::from_id(k.id()), Some(*k));
            let c = k.caps();
            assert_eq!(c.kind, *k);
            assert!(c.bauds.contains(&c.default_baud) || !c.transport.serial(), "{}", k.id());
            assert!(!c.atu_manual || c.atu_modes, "{}", k.id());
            // (auto power needs both ways; a guard needs a band it reports)
            assert!(!c.serial_ptt, "none of these is keyed over its link");
            assert!(c.bands & HF_6M != 0);
        }
        assert_eq!(Kind::from_id("vk3amp"), None);
    }

    fn up(kind: Kind) -> Status {
        Status { kind, link: Link::Up, model: "X".into(), state: State::Standby, ..Default::default() }
    }

    #[test]
    fn commands_need_the_capability_and_a_ready_amplifier() {
        let st = up(Kind::Kpa500);
        assert_eq!(check(&st, Command::Operate, false), Ok(()));
        assert!(check(&st, Command::Level, false).unwrap_err().contains("can't next power level"));
        assert!(check(&st, Command::Antenna(1), false).is_err(), "no antennas");
        let spe = Status { antennas: 4, ..up(Kind::Spe) };
        assert_eq!(check(&spe, Command::Antenna(0), false), Ok(()));
        assert!(check(&spe, Command::Antenna(2), false).is_err(), "it only cycles");
        assert!(check(&spe, Command::ClearFaults, false).is_err(), "no clear command");
        assert!(check(&up(Kind::Kxpa100), Command::PowerOn, false).unwrap_err().contains("can't switch on"));
        let kx = Status { antennas: 2, atu: Atu::Manual, ..up(Kind::Kxpa100) };
        assert_eq!(check(&kx, Command::Antenna(2), false), Ok(()));
        assert_eq!(check(&kx, Command::AtuMode(Atu::Auto), false), Ok(()));
        assert!(
            check(&Status { atu: Atu::None, ..kx.clone() }, Command::AtuMode(Atu::Auto), false).is_err(),
            "no tuner fitted"
        );
        for c in [Command::Operate, Command::Antenna(1), Command::ClearFaults] {
            assert_eq!(check(&kx, c, true).unwrap_err(), "not while transmitting");
        }
        assert_eq!(
            check(&Status { state: State::Tuning, ..kx.clone() }, Command::Antenna(1), false).unwrap_err(),
            "not while it's tuning"
        );
        assert_eq!(
            check(&Status { state: State::Unknown, ..kx.clone() }, Command::Operate, false).unwrap_err(),
            "its state isn't known yet"
        );
        assert_eq!(
            check(&Status { link: Link::NoAnswer, ..kx }, Command::Operate, false).unwrap_err(),
            "the amplifier doesn't answer"
        );
        // switching on: only an answering-not amplifier on an open port
        let off = Status { link: Link::NoAnswer, ..up(Kind::Kpa500) };
        assert_eq!(check(&off, Command::PowerOn, false), Ok(()));
        assert_eq!(
            check(&Status { powering: true, ..off.clone() }, Command::PowerOn, false).unwrap_err(),
            "it's being switched on"
        );
        assert_eq!(check(&up(Kind::Kpa500), Command::PowerOn, false).unwrap_err(), "it's on already");
        let closed = Status { link: Link::Opening, error: "No such file or directory".into(), ..off };
        assert!(check(&closed, Command::PowerOn, false).unwrap_err().contains("can't be opened"));
    }

    #[test]
    fn keying_waits_for_an_amplifier_on_another_band_where_offered() {
        let t0 = Instant::now();
        let mut st =
            Status { model: "ACOM 700S".into(), state: State::Operate, band: 1 << 5, follow: true, ..up(Kind::Acom) };
        let now = |st: &Status, guard| st.now(t0, guard).unwrap();
        assert_eq!(now(&st, true).refusal(14.074e6), None);
        assert_eq!(
            now(&st, true).refusal(7.074e6).as_deref(),
            Some("the ACOM 700S is on 20 m, not 40 m (7.074 MHz): set its band, or put it in standby")
        );
        assert_eq!(now(&st, false).refusal(7.074e6), None, "the guard off");
        assert!(now(&st, true).refusal(4.5e6).unwrap().contains("no band for 4.500 MHz"));
        st.want = Some(3);
        assert_eq!(now(&st, true).refusal(7.074e6).as_deref(), Some("the ACOM 700S is moving to 40 m"));
        st.band = 0b1100;
        assert_eq!(now(&st, true).refusal(7.074e6), None, "60/40 m covers it");
        st.band = 1 << 5;
        st.state = State::Standby;
        assert_eq!(now(&st, true).refusal(7.074e6), None, "bypassed in standby");
        // an Elecraft finds its band from the drive itself: no guard
        let kx = Status { kind: Kind::Kxpa100, state: State::Operate, ..st.clone() };
        assert_eq!(now(&kx, true).refusal(7.074e6), None);
        // transmitting: its readings stand for the antenna's, while fresh
        st.state = State::Transmitting;
        st.fwd_w = 650.0;
        st.swr = 1.3;
        let a = now(&st, true);
        assert_eq!(a.reading(t0).map(|r| r.swr), Some(Some(1.3)));
        assert!(a.reading(t0 + acom::CAPS.fresh).is_none());
        st.state = State::Operate;
        assert!(now(&st, true).reading(t0).is_none());
        assert!(Status { link: Link::NoAnswer, ..st }.now(t0, true).is_none());
    }

    #[test]
    fn reflected_power_comes_from_the_swr_where_it_isnt_read() {
        let t0 = Instant::now();
        let st = Status { state: State::Transmitting, fwd_w: 400.0, swr: 2.0, ..up(Kind::Kpa500) };
        let a = st.now(t0, true).unwrap();
        assert!((a.rev_w - 400.0 / 9.0).abs() < 1e-3, "{}", a.rev_w);
        let st = Status { state: State::Transmitting, fwd_w: 400.0, rev_w: 10.0, swr: 2.0, ..up(Kind::Acom) };
        assert_eq!(st.now(t0, true).unwrap().rev_w, 10.0, "its own reading");
        let st = Status { temp_c: 77.0, temp_unit_unknown: true, ..up(Kind::Spe) };
        assert_eq!(st.now(t0, true).unwrap().temp_c, 0.0, "°C or °F: not used");
    }

    #[test]
    fn speeds_to_try() {
        assert_eq!(bauds(Kind::Acom, "COM3", 0), vec![9600]);
        assert_eq!(bauds(Kind::Kxpa100, "COM3", 0), vec![38400, 4800, 9600, 19200]);
        assert_eq!(bauds(Kind::Kxpa100, "COM3", 9600), vec![9600]);
        assert_eq!(bauds(Kind::Kpa500, "COM3", 0), vec![38400], "a KPA500 is never tried at other speeds");
        assert_eq!(bauds(Kind::Spe, "/dev/ttyUSB0", 0), vec![115200]);
        assert_eq!(bauds(Kind::Kpa1500, "/dev/ttyUSB0", 0), vec![38400]);
        assert_eq!(bauds(Kind::Kpa1500, "192.168.1.50", 38400), vec![0], "on the network: no speed");
        assert_eq!(bauds(Kind::Rfkit, "rf2k.local:8080", 0), vec![0]);
    }
}
