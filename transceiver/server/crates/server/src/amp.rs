//! A linear amplifier's link as the pages see it: what each family can do, and a link's state.

use engine::amp::{self, Caps, Kind, Link, PowerOn, Reading, State, Status};
use wire::pb;

fn reading_pb(r: Reading) -> pb::AmpReading {
    match r {
        Reading::Fwd => pb::AmpReading::AmpFwd,
        Reading::Rev => pb::AmpReading::AmpRev,
        Reading::Swr => pb::AmpReading::AmpSwr,
        Reading::Drive => pb::AmpReading::AmpDrive,
        Reading::Temp => pb::AmpReading::AmpTemp,
        Reading::SupplyV => pb::AmpReading::AmpSupplyV,
        Reading::HighV => pb::AmpReading::AmpHighV,
        Reading::DrainA => pb::AmpReading::AmpDrainA,
        Reading::Diss => pb::AmpReading::AmpDiss,
        Reading::DcIn => pb::AmpReading::AmpDcIn,
        Reading::Rails => pb::AmpReading::AmpRails,
        Reading::MeasuredKhz => pb::AmpReading::AmpMeasuredKhz,
        Reading::OpTime => pb::AmpReading::AmpOpTime,
        Reading::Fan => pb::AmpReading::AmpFan,
        Reading::SwrAtu => pb::AmpReading::AmpSwrAtu,
    }
}

fn power_on_how(p: PowerOn) -> &'static str {
    match p {
        PowerOn::None => "",
        PowerOn::Lines => "lines",
        PowerOn::Command => "command",
    }
}

pub fn caps_pb(c: &Caps) -> pb::AmpCaps {
    pb::AmpCaps {
        kind: c.kind.id().into(),
        maker: c.maker.into(),
        family: c.family.into(),
        bauds: c.bauds.to_vec(),
        default_baud: c.default_baud,
        baud_auto: c.baud_auto,
        power_on: c.power_on != PowerOn::None,
        power_on_how: power_on_how(c.power_on).into(),
        power_off: c.power_off,
        tx_reported: c.tx_reported,
        band_set: c.band_set,
        guard: c.guard,
        readings: c.readings.iter().map(|&r| reading_pb(r) as i32).collect(),
        fault_clear: c.fault_clear,
        atu_modes: c.atu_modes,
        antennas: c.antennas as u32,
        antenna_next_only: c.antenna_next_only,
        levels: c.levels,
        inputs: c.inputs as u32,
        serial_ptt: c.serial_ptt,
        drive_full_w: c.drive_full_w,
        drive_max_w: c.drive_max_w,
        note: c.note.into(),
        atu_manual: c.atu_manual,
        net: c.transport.net().0.into(),
        net_port: c.transport.net().1 as u32,
        serial: c.transport.serial(),
    }
}

/// The families there are drivers for, for GET /api/amps (the Radios window's list, grouped by maker).
pub fn caps_json() -> serde_json::Value {
    let l: Vec<serde_json::Value> = amp::KINDS
        .iter()
        .map(|k| {
            let c = k.caps();
            serde_json::json!({
                "kind": c.kind.id(),
                "maker": c.maker,
                "family": c.family,
                "bauds": c.bauds,
                "defaultBaud": c.default_baud,
                "baudAuto": c.baud_auto,
                "powerOn": c.power_on != PowerOn::None,
                "powerOnHow": power_on_how(c.power_on),
                "powerOff": c.power_off,
                "bandSet": c.band_set,
                "guard": c.guard,
                "serialPtt": c.serial_ptt,
                "driveFullW": c.drive_full_w,
                "driveMaxW": c.drive_max_w,
                "note": c.note,
                "net": c.transport.net().0,
                "netPort": c.transport.net().1,
                "serial": c.transport.serial(),
            })
        })
        .collect();
    serde_json::json!({ "amps": l })
}

fn state_pb(s: State) -> pb::AmpState {
    match s {
        State::Unknown => pb::AmpState::Unknown,
        State::Starting => pb::AmpState::AmpStarting,
        State::Standby => pb::AmpState::AmpStandby,
        State::Operate => pb::AmpState::AmpOperate,
        State::Transmitting => pb::AmpState::AmpTransmitting,
        State::Tuning => pb::AmpState::AmpTuning,
        State::Menu => pb::AmpState::AmpMenu,
        State::SwitchingOff => pb::AmpState::AmpSwitchingOff,
        State::Cooling => pb::AmpState::AmpCooling,
    }
}

pub fn link_name(l: Link) -> &'static str {
    match l {
        Link::Opening => "opening",
        Link::NoAnswer => "no answer",
        Link::Up => "up",
    }
}

/// A link's state for the page, with the transmit frequency's band against the amplifier's.
pub fn status_pb(a: &Status, freq_hz: f64, transverter: bool) -> pb::AmpStatus {
    let caps = a.kind.caps();
    // (the transmit frequency's band: none through a transverter, or off the amplifier's bands)
    let tx_band = if transverter { None } else { amp::band_of(freq_hz).filter(|&b| caps.bands & (1 << b) != 0) };
    let up = a.link == Link::Up;
    pb::AmpStatus {
        caps: Some(caps_pb(caps)),
        port: a.port.clone(),
        baud: a.baud,
        link: link_name(a.link).into(),
        error: a.error.clone(),
        model: if up { a.model.clone() } else { String::new() },
        firmware: a.firmware.clone(),
        serial: a.serial.clone(),
        state: state_pb(a.state) as i32,
        state_name: if a.state_name.is_empty() { a.state.name().into() } else { a.state_name.clone() },
        band: amp::bands_name(a.band),
        band_lo_khz: a.band_lo_khz as u32,
        band_hi_khz: a.band_hi_khz as u32,
        tx_band: tx_band.map_or(String::new(), |b| amp::HAM[b].name.to_string()),
        band_ok: tx_band.is_some_and(|b| a.band & (1 << b) != 0),
        follow: a.follow,
        want: a.want.filter(|&b| a.band & (1 << b) == 0).map_or(String::new(), |b| amp::HAM[b].name.to_string()),
        note: a.note.clone(),
        powering: a.powering,
        fwd_w: a.fwd_w,
        rev_w: a.rev_w,
        swr: a.swr,
        swr_atu: a.swr_atu,
        drive_w: a.drive_w,
        temp_c: a.temp_c,
        temp2_c: a.temp2_c,
        temp3_c: a.temp3_c,
        temp_unit_unknown: a.temp_unit_unknown,
        supply_v: a.supply_v,
        hv_v: a.hv_v,
        drain_a: a.drain_a,
        diss_w: a.diss_w,
        dc_in_w: a.dc_in_w,
        vcc5_v: a.vcc5_v,
        vcc26_v: a.vcc26_v,
        carrier_khz: a.carrier_khz,
        op_time_s: a.op_time_s,
        fan: a.fan as u32,
        fault: a.fault.clone(),
        fault_code: a.fault_code.clone(),
        fault_detail: a.fault_detail.clone(),
        warning: a.warning.clone(),
        warning_code: a.warning_code.clone(),
        hard_faults: a.hard_faults,
        antenna: a.antenna as u32,
        antennas: a.antennas as u32,
        atu: a.atu.name().into(),
        level: a.level.clone(),
        input: a.input as u32,
        attenuator: a.attenuator,
        atten_reason: a.atten_reason.clone(),
        rated_w: a.rated_w,
        max_w: a.max_w,
        rev_rated_w: a.rev_rated_w,
        rev_max_w: a.rev_max_w,
        hot_c: a.hot_c,
    }
}

/// A command from the page.
pub fn command(c: &pb::AmpCommand) -> Result<amp::Command, String> {
    use amp::Command;
    Ok(match pb::AmpAction::try_from(c.action).map_err(|_| "an action this server doesn't know".to_string())? {
        pb::AmpAction::AmpOperateCmd => Command::Operate,
        pb::AmpAction::AmpStandbyCmd => Command::Standby,
        pb::AmpAction::AmpPowerOff => Command::PowerOff,
        pb::AmpAction::AmpPowerOn => Command::PowerOn,
        pb::AmpAction::AmpClearFaults => Command::ClearFaults,
        pb::AmpAction::AmpAntenna => Command::Antenna(c.arg.min(32) as u8),
        pb::AmpAction::AmpAtuMode => Command::AtuMode(match c.arg {
            1 => amp::Atu::Auto,
            2 => amp::Atu::Manual,
            3 => amp::Atu::Bypass,
            _ => return Err("a tuner mode: 1 auto, 2 manual, 3 bypass".into()),
        }),
        pb::AmpAction::AmpLevel => Command::Level,
        pb::AmpAction::AmpInput => Command::Input,
        pb::AmpAction::Unspecified => return Err("no action".into()),
    })
}

/// A family by its id ("" none).
pub fn kind(id: &str) -> Result<Option<Kind>, String> {
    if id.trim().is_empty() {
        return Ok(None);
    }
    Kind::from_id(id.trim()).map(Some).ok_or_else(|| format!("no amplifier family \"{id}\" on this server"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reading_and_state_has_its_wire_name() {
        for k in amp::KINDS {
            let c = caps_pb(k.caps());
            assert_eq!(c.readings.len(), k.caps().readings.len());
            assert!(c.readings.iter().all(|&r| r != pb::AmpReading::Unspecified as i32));
        }
        let st = Status {
            kind: Kind::Acom,
            link: Link::Up,
            model: "ACOM 700S".into(),
            state: State::Operate,
            band: 0b1100,
            ..Default::default()
        };
        let p = status_pb(&st, 7.074e6, false);
        assert_eq!(
            (p.band.as_str(), p.tx_band.as_str(), p.band_ok, p.state_name.as_str()),
            ("60/40 m", "40 m", true, "operate")
        );
        let p = status_pb(&st, 14.074e6, false);
        assert_eq!((p.tx_band.as_str(), p.band_ok), ("20 m", false));
        assert_eq!(status_pb(&st, 14.074e6, true).tx_band, "", "a transverter's IF");
        assert_eq!(status_pb(&st, 70.2e6, false).tx_band, "", "4 m: not one of an ACOM's bands");
        assert_eq!(kind("kpa500"), Ok(Some(Kind::Kpa500)));
        let c = caps_pb(Kind::Rfkit.caps());
        assert_eq!((c.net.as_str(), c.net_port, c.serial, c.atu_manual), ("http", 8080, false, false));
        let c = caps_pb(Kind::Kpa1500.caps());
        assert_eq!((c.net.as_str(), c.net_port, c.serial, c.atu_modes, c.atu_manual), ("tcp", 1500, true, true, false));
        let j = caps_json();
        assert!(
            j["amps"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a["kind"] == "rfkit" && a["net"] == "http" && a["netPort"] == 8080 && a["serial"] == false)
        );
        assert_eq!(kind(""), Ok(None));
        assert!(kind("vk3amp").is_err());
        assert_eq!(
            command(&pb::AmpCommand { action: pb::AmpAction::AmpAtuMode as i32, arg: 3 }),
            Ok(amp::Command::AtuMode(amp::Atu::Bypass))
        );
        assert!(command(&pb::AmpCommand { action: pb::AmpAction::AmpAtuMode as i32, arg: 9 }).is_err());
    }
}
