//! What a kbridge says about itself: the probe (TCP hello "KIWI-OFFLOAD-INF\n" -> one JSON line, then it closes; no
//! side effects, answered while a host is attached too) and the same JSON from op 10 on an attached host's control
//! connection (a `KOJ1` record). Every field is optional here: kbridge only ever adds keys (`ko_info_json` in
//! `bridge/kbridge.c` lists them).

use crate::Error;
use crate::net::connect_any;
use crate::plan::{Board, BoardKind, Budget};
use crate::wire::HELLO_INFO;
use serde::Deserialize;
use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

/// The GPS receiver's state (never the antenna's position: the probe needs no login).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Gps {
    /// "no signal", "acquiring", "tracking" or "fix".
    pub state: String,
    pub channels: u32,
    pub tracking: u32,
    pub used: u32,
    pub fixes: u32,
    pub last_solution_s: u32,
    /// The ADC clock's error GPS measured (ppm).
    pub adc_ppm: f64,
    /// The correction the tuning uses now (ppm) and where it comes from: "gps", "saved" (the last GPS measurement,
    /// after a restart), "manual" or "nominal" (none: every frequency off by the oscillator's own error).
    pub tuning_ppm: f64,
    pub tuning_clock: String,
    pub pps: bool,
    pub position_known: bool,
}

/// The front end: ADC overload (clipping) and the RF attenuator.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Hw {
    pub model: u32,
    pub adc_overload_per_s: f64,
    pub adc_overload_total: u64,
    /// Seconds since the last overload (-1: none seen).
    pub adc_overload_age_s: f64,
    pub attenuator: bool,
    pub attenuator_db: f64,
}

/// Groups the FPGA's packer dropped this host session, per link.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Drops {
    pub spi: u64,
    pub lanes: u64,
}

/// kbridge's description of itself.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Info {
    pub kiwi_offload: u32,
    /// kbridge's version.
    pub kbridge: String,
    /// The FPGA image loaded, and its build date and time (the image name is the same in every release).
    pub fpga: String,
    pub fpga_build: String,
    pub ddcs: u32,
    /// DDCs 0..narrow_ddcs decimate past `max_r`.
    pub narrow_ddcs: u32,
    /// The most DDCs the host / kweb may hold (`[pool]`).
    pub host_ddcs: u32,
    pub web_ddcs: u32,
    pub spi_max_bps: f64,
    /// 0: the lanes are off (and on a FlyDog, which has none).
    pub lanes_max_bps: f64,
    /// The allocator's ceiling for everything together.
    pub total_max_bps: f64,
    /// What the raw snapshots take, on `snapshot_link` ("spi", "lanes", "off").
    pub snapshot_bps: f64,
    pub snapshot_link: String,
    /// The ADC clock: measured against GPS once it has been, else nominal.
    pub adc_hz: f64,
    pub ext_clock: bool,
    pub time_frames: bool,
    /// "gps", "system clock" or "none".
    pub time_source: String,
    pub host_attached: bool,
    /// The attached host's address and label.
    pub host: String,
    pub host_label: String,
    pub host_ddcs_in_use: u32,
    pub web_ddcs_in_use: u32,
    /// Slices of kbridge's own `[host]` config: applied whenever a host attaches, with ids 0..standing_slices.
    pub standing_slices: u32,
    pub max_slice: u32,
    /// The Kiwi's clock (Unix seconds).
    pub utc: f64,
    pub time_map_age_s: f64,
    pub gps: Option<Gps>,
    pub hw: Option<Hw>,
    pub fpga_drops: Drops,
    /// "beaglebone" (a KiwiSDR) or "rpi" (a FlyDog SDR); empty from a kbridge older than the FlyDog's.
    pub board: String,
    /// 14 or 16: the raw snapshots' full scale.
    pub adc_bits: u32,
    pub cores: u32,
    /// The largest R on DDCs 0..narrow_ddcs and on the others (0: a kbridge older than these: the KiwiSDR's).
    pub narrow_max_r: u32,
    pub max_r: u32,
}

impl Info {
    /// The JSON, if it is a kbridge's.
    pub fn parse(json: &[u8]) -> Option<Info> {
        serde_json::from_slice::<Info>(json).ok().filter(|i| i.kiwi_offload >= 1)
    }

    /// The board this kbridge runs on: its kind, R limits and nominal ADC clock. `adc_hz` here is the clock GPS
    /// measured, when it has; kbridge picks R, tunes and counts its budgets with the nominal one, so a figure within
    /// 0.1 % of the board's nominal clock is taken as that clock, anything further off (`[kbridge] adc_hz`, an
    /// external clock) as given.
    pub fn hardware(&self) -> Board {
        let mut b = Board::of(if self.board == "rpi" { BoardKind::FlyDog } else { BoardKind::KiwiSdr });
        if self.narrow_max_r > 0 {
            b.narrow_max_r = self.narrow_max_r;
        }
        if self.max_r > 0 {
            b.max_r = self.max_r.min(b.narrow_max_r);
        }
        if self.narrow_ddcs > 0 {
            b.narrow_ddcs = self.narrow_ddcs;
        }
        if self.adc_hz > 0.0 && (self.adc_hz / b.adc_hz - 1.0).abs() > 1e-3 {
            b.adc_hz = self.adc_hz;
        }
        b
    }

    /// The links' budgets as kbridge's allocator counts them, the snapshots included.
    pub fn budget(&self) -> Budget {
        let mut total = self.total_max_bps;
        if total <= 0.0 {
            // (older kbridges: what the two links carry, or SPI alone)
            total = self.spi_max_bps + self.lanes_max_bps.max(0.0);
        }
        Budget {
            spi_max_bps: self.spi_max_bps,
            lanes_max_bps: self.lanes_max_bps.max(0.0),
            total_max_bps: total,
            snapshot_bps: if self.snapshot_link == "off" { 0.0 } else { self.snapshot_bps },
            snapshot_lanes: self.snapshot_link == "lanes",
            adc_nominal_hz: self.hardware().adc_hz,
        }
    }

    /// Who holds the host port, in words ("hl2trx (192.168.1.20:50312)"), or `None` when no one does.
    pub fn holder(&self) -> Option<String> {
        if !self.host_attached {
            return None;
        }
        Some(holder_words(&self.host_label, &self.host))
    }
}

pub(crate) fn holder_words(label: &str, addr: &str) -> String {
    match (label.trim(), addr.trim()) {
        ("", "") => String::new(),
        ("", a) => a.to_string(),
        (l, "") => l.to_string(),
        (l, a) => format!("{l} ({a})"),
    }
}

/// Ask a kbridge what it is, without attaching (nothing on the Kiwi changes). `timeout` bounds the connection and
/// the answer each.
pub fn probe(host: &str, port: u16, timeout: Duration) -> Result<Info, Error> {
    let s = connect_any(host, port, timeout)?;
    probe_on(s, timeout).map_err(|e| match e {
        Error::Unreachable(m) => Error::Unreachable(format!("{host}:{port}: {m}")),
        e => e,
    })
}

/// The probe on a connected socket.
pub(crate) fn probe_on(mut s: std::net::TcpStream, timeout: Duration) -> Result<Info, Error> {
    let _ = s.set_read_timeout(Some(timeout));
    let _ = s.set_write_timeout(Some(timeout));
    s.write_all(HELLO_INFO).map_err(|e| Error::Unreachable(e.to_string()))?;
    let t_end = Instant::now() + timeout;
    let mut d = Vec::new();
    let mut b = [0u8; 4096];
    loop {
        match s.read(&mut b) {
            Ok(0) => break,
            Ok(n) => {
                d.extend_from_slice(&b[..n]);
                if d.contains(&b'\n') || d.len() > 65536 {
                    break;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
        if Instant::now() >= t_end {
            break;
        }
    }
    if d.is_empty() {
        return Err(Error::NotKbridge("it answered but sent no description (an older kbridge?)".into()));
    }
    let line = d.split(|&c| c == b'\n').next().unwrap_or(&d);
    Info::parse(line).ok_or_else(|| Error::NotKbridge("its answer is not a kiwi-offload kbridge's".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The user's box, 2026-12-19 (kbridge 5e20ee6).
    pub(crate) const REAL: &str = r#"{"kiwi_offload":1,"kbridge":"5e20ee6","fpga":"kiwi-offload.bit","fpga_build":"2026/12/01 16:29:16","ddcs":14,"narrow_ddcs":4,"host_ddcs":13,"web_ddcs":3,"spi_max_bps":39000000,"lanes_max_bps":45000000,"total_max_bps":84000000,"snapshot_bps":2793094,"snapshot_link":"spi","adc_hz":66666368.2,"ext_clock":false,"time_frames":true,"time_source":"system clock","host_attached":false,"host":"","host_label":"","host_ddcs_in_use":0,"web_ddcs_in_use":0,"standing_slices":1,"max_slice":14,"utc":1797710131.785,"time_map_age_s":0.78,"gps":{"state":"acquiring","channels":4,"tracking":0,"used":0,"fixes":0,"last_solution_s":255,"adc_ppm":-3.478,"tuning_ppm":-3.475,"tuning_clock":"gps","pps":true,"position_known":true},"hw":{"model":2,"adc_overload_per_s":0.0,"adc_overload_total":0,"adc_overload_age_s":-1,"attenuator":true,"attenuator_db":0.0},"fpga_drops":{"spi":0,"lanes":0},"board":"beaglebone","adc_bits":14,"cores":1,"narrow_max_r":511,"max_r":256}"#;

    #[test]
    fn the_real_reply() {
        let i = Info::parse(REAL.as_bytes()).unwrap();
        assert_eq!((i.ddcs, i.narrow_ddcs, i.host_ddcs, i.web_ddcs), (14, 4, 13, 3));
        assert_eq!((i.spi_max_bps, i.lanes_max_bps, i.total_max_bps), (39e6, 45e6, 84e6));
        assert_eq!(i.adc_hz, 66666368.2);
        assert_eq!((i.time_source.as_str(), i.standing_slices, i.max_slice), ("system clock", 1, 14));
        assert_eq!(i.fpga_build, "2026/12/01 16:29:16");
        let g = i.gps.as_ref().unwrap();
        assert_eq!((g.state.as_str(), g.tuning_clock.as_str(), g.adc_ppm), ("acquiring", "gps", -3.478));
        let h = i.hw.as_ref().unwrap();
        assert_eq!((h.model, h.attenuator, h.adc_overload_age_s), (2, true, -1.0));
        assert_eq!(i.holder(), None);
        // decimation and budgets with the nominal clock (the measured one is -3.5 ppm off)
        let b = i.hardware();
        assert_eq!((b.adc_hz, b.narrow_max_r, b.max_r, b.narrow_ddcs), (66_666_600.0, 511, 256, 4));
        let bu = i.budget();
        assert_eq!((bu.total_max_bps, bu.snapshot_bps, bu.snapshot_lanes), (84e6, 2793094.0, false));
    }

    #[test]
    fn tolerant_of_missing_and_new_keys() {
        let j = br#"{"kiwi_offload":1,"kbridge":"d4393d5","ddcs":13,"host_ddcs":10,"spi_max_bps":40000000,"lanes_max_bps":0,
            "snapshot_link":"spi","gps":{"state":"fix","tracking":4,"pps":true},"hw":{"adc_overload_per_s":12.5},
            "a_key_from_the_future":[1,2,3],"host_attached":true,"host":"10.0.0.2:4000","host_label":"krec"}"#;
        let i = Info::parse(j).unwrap();
        assert_eq!((i.ddcs, i.host_ddcs, i.lanes_max_bps), (13, 10, 0.0));
        assert_eq!(i.hardware(), Board::KIWISDR); // (no board keys: an older kbridge, a KiwiSDR)
        assert_eq!(i.gps.as_ref().unwrap().tracking, 4);
        assert_eq!(i.hw.as_ref().unwrap().adc_overload_per_s, 12.5);
        assert_eq!(i.holder().unwrap(), "krec (10.0.0.2:4000)");
        assert_eq!(i.budget().total_max_bps, 40e6); // (no total: SPI alone)
        assert!(Info::parse(b"{\"something\":1}").is_none());
        assert!(Info::parse(b"{\"kiwi_offload\":0}").is_none());
        assert!(Info::parse(b"not json").is_none());
        let n = Info::parse(br#"{"kiwi_offload":1,"gps":null,"hw":null}"#).unwrap();
        assert!(n.gps.is_none() && n.hw.is_none());
    }

    #[test]
    fn the_board_from_the_info() {
        // a FlyDog's info, GPS measuring its clock 18.8 ppm slow: decimation uses the nominal 125 MHz
        let j =
            br#"{"kiwi_offload":1,"ddcs":13,"narrow_ddcs":4,"host_ddcs":13,"spi_max_bps":52000000,"lanes_max_bps":0,
            "total_max_bps":52000000,"snapshot_bps":2796752,"snapshot_link":"spi","adc_hz":124997651.0,"board":"rpi",
            "adc_bits":16,"cores":4,"narrow_max_r":1023,"max_r":511}"#;
        let i = Info::parse(j).unwrap();
        assert_eq!(i.hardware(), Board::FLYDOG);
        assert_eq!(i.hardware().r_for_width(52e3), Some(961));
        let k = Info { board: "beaglebone".into(), adc_hz: 66_667_350.0, narrow_max_r: 511, max_r: 256, ..i.clone() };
        assert_eq!(k.hardware(), Board::KIWISDR);
        let old = Info { narrow_max_r: 511, max_r: 256, ..i.clone() };
        assert_eq!((old.hardware().narrow_max_r, old.hardware().max_r, old.hardware().adc_hz), (511, 256, 125e6));
        // an adc_hz override far from the nominal clock is taken as it is
        assert_eq!(Info { adc_hz: 100e6, ..i }.hardware().adc_hz, 100e6);
    }

    #[test]
    fn holders_in_words() {
        assert_eq!(holder_words("", ""), "");
        assert_eq!(holder_words("", "1.2.3.4:5"), "1.2.3.4:5");
        assert_eq!(holder_words("HPSDR bridge", ""), "HPSDR bridge");
    }
}
