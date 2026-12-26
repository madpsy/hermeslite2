//! What it's told: the command line, and a file with the same options, a line each.

use clap::{ArgAction, Parser, ValueEnum};
use packet::rx::Emphasis;
use packet::{Fx25, Il2p, Modem};

/// The release's, when it's built for one.
pub const VERSION: &str = match option_env!("HL2_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

/// Packet radio without a browser: it takes a receiver on an hl2trx server, decodes the packet on it, and is the modem
/// behind the server's KISS TNC. Packet programs connect to the server's KISS port (8100, as a rule). It only receives
/// unless told to --transmit.
#[derive(Parser, Clone, Debug)]
#[command(name = "hl2trx-packet", version = VERSION, args_override_self = true, max_term_width = 110)]
pub struct Args {
    /// A file of options, a line each, without the dashes ("band 40eu"); a # at the start of a line or after a space
    /// begins a comment. What's on the command line wins
    #[arg(long, value_name = "FILE")]
    pub config: Option<String>,

    // ---- the server ----
    /// The hl2trx server: a name or address, or its page's URL. Without http:// it's https, but on this computer
    #[arg(long, short, default_value = "http://127.0.0.1:8073", help_heading = "Server")]
    pub server: String,
    /// The server's password; not needed on the server's own computer. Better in --password-file or the environment: other
    /// users of this computer can see a command line
    #[arg(long, env = "HL2TRX_PASSWORD", hide_env_values = true, help_heading = "Server")]
    pub password: Option<String>,
    /// A file with the password in it
    #[arg(long, value_name = "FILE", help_heading = "Server")]
    pub password_file: Option<String>,
    /// The server's certificate authority: the file it gives at https://SERVER/ca.crt
    #[arg(long, value_name = "FILE", help_heading = "Server")]
    pub ca: Option<String>,
    /// Take any certificate. Whoever is between here and the server could then read the password
    #[arg(long, help_heading = "Server")]
    pub insecure: bool,
    /// The radio: its number, name, address or MAC address. Without it, the first that's free (one that may transmit, with
    /// --transmit), or the one the session has
    #[arg(long, short, help_heading = "Server")]
    pub radio: Option<String>,
    /// The session of hl2trx to run as, needed: its radio is shared with the browsers on it. Without this, the server's
    /// are listed
    #[arg(long, value_name = "NAME", help_heading = "Server")]
    pub session: Option<String>,

    // ---- where ----
    /// A frequency packet is on, with its sideband, modem and centre, any of which can be set otherwise below
    #[arg(long, short, value_enum, help_heading = "Frequency")]
    pub band: Option<Band>,
    /// The dial frequency, MHz (the carrier, not the signal)
    #[arg(long, short, value_name = "MHZ", value_parser = mhz, help_heading = "Frequency")]
    pub freq: Option<f64>,
    /// The mode [default: usb, or fm for the G3RUH modems]
    #[arg(long, short, value_enum, help_heading = "Frequency")]
    pub mode: Option<Side>,

    // ---- the modem ----
    /// A modem and its error correction as TNCs pair them on HF, any of which can be set otherwise below. With --band, the
    /// centre stays the band's where the modem fits there
    #[arg(long, value_enum, help_heading = "Modem")]
    pub setup: Option<Setup>,
    /// The modem (--list-modems says what each is) [default: afsk300]
    #[arg(long, short = 'M', value_name = "ID", value_parser = modem, help_heading = "Modem")]
    pub modem: Option<Modem>,
    /// The signal's middle in the audio, Hz: where it listens, and sends [default: 1700]
    #[arg(long, short, value_name = "HZ", value_parser = clap::value_parser!(u16).range(300..=3300), help_heading = "Modem")]
    pub centre: Option<u16>,
    /// IL2P: not at all, received beside AX.25, sent too, or nothing but IL2P [default: off]
    #[arg(long, value_enum, value_name = "HOW", help_heading = "Modem")]
    pub il2p: Option<Il2pArg>,
    /// IL2P with its CRC, sent and expected [default: false]
    #[arg(long, value_name = "true|false", num_args = 0..=1, require_equals = true, default_missing_value = "true", help_heading = "Modem")]
    pub il2p_crc: Option<bool>,
    /// IL2P frames whose CRC is wrong are kept
    #[arg(long, help_heading = "Modem")]
    pub il2p_keep: bool,
    /// FX.25: not at all, received beside AX.25, or sent too [default: receive]
    #[arg(long, value_enum, value_name = "HOW", help_heading = "Modem")]
    pub fx25: Option<Fx25Arg>,
    /// ARDOP packet's data mode, 0 (4PSK/200) to 12 (16QAM/2000)
    #[arg(long, value_name = "N", default_value_t = 0, value_parser = clap::value_parser!(u8).range(0..=12), help_heading = "Modem")]
    pub ardop_mode: u8,

    // ---- receiving ----
    /// The receiver's bandwidth, Hz, about the signal: narrower keeps strong stations beside it from turning the gain
    /// down. In FM, both sides of the carrier together [default: 100 to 3300 Hz of audio; FM 14000 to 20000]
    #[arg(long, short = 'w', value_name = "HZ", value_parser = clap::value_parser!(u16).range(200..=32000), help_heading = "Receiving")]
    pub bandwidth: Option<u16>,
    /// The radio's receive high-pass, against strong medium-wave stations: cuts below 3 MHz. Needs a filter board
    /// [default: false]
    #[arg(long, value_name = "true|false", num_args = 0..=1, require_equals = true, default_missing_value = "true", help_heading = "Receiving")]
    pub hpf: Option<bool>,
    /// The radio's receive band filter (a low-pass each): by hand, or the one for the frequency. Needs a filter board.
    /// What's sent always goes through its band's own [default: none]
    #[arg(long, value_enum, value_name = "BAND", help_heading = "Receiving")]
    pub band_filter: Option<BandFilter>,
    /// Extra receivers each side of the centre, for stations off frequency (0 to 8)
    #[arg(long, value_name = "N", default_value_t = 0, value_parser = clap::value_parser!(u8).range(0..=8), help_heading = "Receiving")]
    pub pairs: u8,
    /// How far apart they are, Hz
    #[arg(long, value_name = "HZ", default_value_t = 30, value_parser = clap::value_parser!(u16).range(5..=200), help_heading = "Receiving")]
    pub pair_spacing: u16,
    /// Treble lifted ahead of the receiver, dB an octave, or all three at once
    #[arg(long, value_enum, value_name = "DB", default_value = "none", help_heading = "Receiving")]
    pub emphasis: EmphasisArg,
    /// Try a frame that fails its check again with each doubtful bit turned over
    #[arg(long, help_heading = "Receiving")]
    pub bit_recovery: bool,
    /// How strong a signal makes the channel "in use": lower, sooner
    #[arg(long, value_name = "N", default_value_t = 40, value_parser = clap::value_parser!(u16).range(1..=200), help_heading = "Receiving")]
    pub dcd: u16,

    // ---- sending ----
    /// Programs on the KISS port may transmit, at --drive. Without it nothing is sent, whatever they ask
    #[arg(long, value_name = "true|false", num_args = 0..=1, require_equals = true, default_missing_value = "true", default_value = "false", action = ArgAction::Set, help_heading = "Transmitting")]
    pub transmit: bool,
    /// The radio's drive, 0 to 15 (needed to transmit)
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u8).range(0..=15), help_heading = "Transmitting")]
    pub drive: Option<u8>,
    /// The signal's level, dB from that drive
    #[arg(long, value_name = "DB", default_value_t = 0, allow_negative_numbers = true, value_parser = clap::value_parser!(i8).range(-30..=0), help_heading = "Transmitting")]
    pub level: i8,
    /// Sent before the first frame, ms
    #[arg(long, value_name = "MS", default_value_t = 250, value_parser = clap::value_parser!(u32).range(0..=5000), help_heading = "Transmitting")]
    pub txdelay: u32,
    /// Sent after the last frame, ms
    #[arg(long, value_name = "MS", default_value_t = 50, value_parser = clap::value_parser!(u32).range(0..=1000), help_heading = "Transmitting")]
    pub txtail: u32,
    /// Between two looks at whether the channel is clear, ms
    #[arg(long, value_name = "MS", default_value_t = 100, value_parser = clap::value_parser!(u32).range(10..=2000), help_heading = "Transmitting")]
    pub slottime: u32,
    /// How readily it sends at each clear slot: 255, at once; 63, one time in four
    #[arg(long, value_name = "N", default_value_t = 128, value_parser = clap::value_parser!(u32).range(1..=255), help_heading = "Transmitting")]
    pub persist: u32,
    /// AFSK 1200 and 2400: the high tone sent louder than the low one, dB
    #[arg(long, value_name = "DB", default_value_t = 0, value_parser = clap::value_parser!(u32).range(0..=12), help_heading = "Transmitting")]
    pub high_tone: u32,

    // ---- the TNC ----
    /// Be the TNC even if a browser's packet decoder is it now (once, at the start)
    #[arg(long, help_heading = "TNC")]
    pub take: bool,
    /// Don't list the frames heard and sent
    #[arg(long, short, overrides_with = "verbose")]
    pub quiet: bool,
    /// Print everything: each frame's bytes too, every step of those sent, and the channel in use and clear
    #[arg(long, short, overrides_with = "quiet")]
    pub verbose: bool,
    /// The modems, and what each is for
    #[arg(long, action = ArgAction::SetTrue)]
    pub list_modems: bool,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq)]
pub enum Band {
    /// 3.5911 USB: Europe's network, mostly at night
    #[value(name = "80")]
    M80,
    /// 7.04945 USB: Europe's network, in IL2P
    #[value(name = "40eu")]
    M40Eu,
    /// 7.104 LSB: the Americas' keyboards and mailboxes (Net 40)
    #[value(name = "40us")]
    M40Us,
    /// 10.1476 USB: HF APRS
    #[value(name = "30")]
    M30,
    /// 14.105 LSB: Network 105, worldwide
    #[value(name = "20")]
    M20,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Usb,
    Lsb,
    Fm,
}

/// (Those of the page's "HF setup" list.)
#[derive(ValueEnum, Clone, Copy, Debug, PartialEq)]
pub enum Setup {
    /// AFSK 300, plain AX.25: what nearly every station on HF has
    #[value(name = "afsk300")]
    Afsk300,
    /// AFSK 300 in IL2P with its CRC
    #[value(name = "afsk300-il2p")]
    Afsk300Il2p,
    /// BPSK 300 in IL2P with its CRC, at 1500 Hz: the best for weak signals
    #[value(name = "bpsk300-il2p")]
    Bpsk300Il2p,
    /// BPSK 1200 in IL2P with its CRC, at 1500 Hz: 2.4 kHz wide
    #[value(name = "bpsk1200-il2p")]
    Bpsk1200Il2p,
    /// QPSK V.26A 2400 in IL2P with its CRC, at 1500 Hz: 2.4 kHz wide, both stations on the same sideband
    #[value(name = "qpsk2400-il2p")]
    Qpsk2400Il2p,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq)]
pub enum Il2pArg {
    Off,
    Receive,
    Both,
    Only,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq)]
pub enum Fx25Arg {
    Off,
    Receive,
    Both,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq)]
pub enum BandFilter {
    #[value(alias = "off")]
    None,
    /// The frequency's own
    Auto,
    #[value(name = "160")]
    M160,
    #[value(name = "80")]
    M80,
    #[value(name = "60-40", aliases = ["60", "40"])]
    M40,
    #[value(name = "30-20", aliases = ["30", "20"])]
    M20,
    #[value(name = "17-15", aliases = ["17", "15"])]
    M15,
    #[value(name = "12-10", aliases = ["12", "10"])]
    M10,
}

/// The filter board's low-passes, as the server has them: the bands, the top of what each passes, its pin.
pub const LOW_PASSES: [(BandFilter, &str, f64, u32); 6] = [
    (BandFilter::M160, "160 m", 2.0e6, 0x01),
    (BandFilter::M80, "80 m", 4.0e6, 0x02),
    (BandFilter::M40, "60/40 m", 7.3e6, 0x04),
    (BandFilter::M20, "30/20 m", 14.35e6, 0x08),
    (BandFilter::M15, "17/15 m", 21.45e6, 0x10),
    (BandFilter::M10, "12/10 m", 29.7e6, 0x20),
];
/// Its high-pass loses nothing from here up.
pub const HIGH_PASS_FROM: f64 = 3.0e6;

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq)]
pub enum EmphasisArg {
    None,
    #[value(name = "6")]
    Db6,
    #[value(name = "12")]
    Db12,
    All,
}

fn mhz(s: &str) -> Result<f64, String> {
    let v: f64 = s.parse().map_err(|_| "a frequency in MHz, as 14.105".to_string())?;
    if (0.01..=38.4).contains(&v) { Ok(v) } else { Err("the radio goes from 0.01 to 38.4 MHz".into()) }
}

fn modem(s: &str) -> Result<Modem, String> {
    Modem::by_id(&s.to_ascii_lowercase()).ok_or_else(|| {
        let ids: Vec<&str> = Modem::ALL.iter().map(|m| m.id()).collect();
        format!("one of {}", ids.join(", "))
    })
}

/// The modem and where it is, all of it settled.
#[derive(Clone, Debug, PartialEq)]
pub struct Tnc {
    pub dial_hz: f64,
    pub side: Side,
    pub modem: Modem,
    pub centre: f32,
    pub il2p: Il2p,
    pub il2p_crc: bool,
    pub fx25: Fx25,
    /// The receiver's passband, Hz from the dial.
    pub passband: (i32, i32),
    /// The radio's receive filters: the high-pass, and a low-pass's pin (0: none).
    pub hpf: bool,
    pub lpf: u32,
}

/// What a modem's signal takes up, Hz (ARDOP packet's: its data mode's).
fn width(m: Modem, ardop_mode: u8) -> f32 {
    match m {
        Modem::Afsk300 => 500.0,
        Modem::Afsk600 => 900.0,
        Modem::Afsk1200 => 1_600.0,
        Modem::Bpsk1200 | Modem::Qpsk2400 | Modem::V26a2400 | Modem::V26b2400 => 2_500.0,
        Modem::Bpsk600 => 1_250.0,
        Modem::Bpsk300 | Modem::Qpsk600 | Modem::Psk8_900 => 625.0,
        Modem::Mpsk400 => 850.0,
        Modem::Ardop => match ardop_mode {
            0..=4 => 500.0,
            5..=8 => 1_000.0,
            9 => 2_000.0,
            _ => 2_500.0,
        },
        Modem::Ruh4800 | Modem::Ruh9600 => 0.0,
        _ => 2_800.0,
    }
}

impl Args {
    /// From the command line, and the file it names.
    pub fn read() -> Args {
        let given: Vec<String> = std::env::args().collect();
        // (looked for by itself: what the command line lacks may be in the file)
        let path = given.iter().enumerate().skip(1).find_map(|(i, a)| match a.strip_prefix("--config") {
            Some("") => given.get(i + 1).cloned(),
            Some(v) => v.strip_prefix('=').map(String::from),
            None => None,
        });
        let Some(path) = path else { return Args::parse_from(&given) };
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
            eprintln!("{path}: {e}");
            std::process::exit(2);
        });
        Args::parse_from(with_file(&given, &text))
    }

    pub fn tnc(&self) -> Result<Tnc, String> {
        // (dial, side, centre, IL2P with its CRC)
        let band = self.band.map(|b| match b {
            Band::M80 => (3.5911, Side::Usb, 1_000.0, false),
            Band::M40Eu => (7.04945, Side::Usb, 850.0, true),
            Band::M40Us => (7.104, Side::Lsb, 1_700.0, false),
            Band::M30 => (10.1476, Side::Usb, 1_700.0, false),
            Band::M20 => (14.105, Side::Lsb, 1_700.0, false),
        });
        let setup = self.setup.map(|s| match s {
            Setup::Afsk300 => (Modem::Afsk300, 1_700.0, false),
            Setup::Afsk300Il2p => (Modem::Afsk300, 1_700.0, true),
            Setup::Bpsk300Il2p => (Modem::Bpsk300, 1_500.0, true),
            Setup::Bpsk1200Il2p => (Modem::Bpsk1200, 1_500.0, true),
            Setup::Qpsk2400Il2p => (Modem::V26a2400, 1_500.0, true),
        });
        if self.transmit && self.drive.is_none() {
            return Err("--transmit needs --drive, 0 to 15: the radio's power".into());
        }
        let mhz = self.freq.or(band.map(|b| b.0)).ok_or("where? --band, or --freq with the dial in MHz")?;
        let modem = self.modem.or(setup.map(|s| s.0)).unwrap_or(Modem::Afsk300);
        let side = self.mode.or(band.map(|b| b.1)).unwrap_or(if modem.fm_only() { Side::Fm } else { Side::Usb });
        if modem.fm_only() && side != Side::Fm {
            return Err(format!("{} is sent in FM only", modem.name()));
        }
        // (a setup's or another modem's own IL2P is what the band's stations would have)
        let il2p = setup.map(|s| s.2).or(band.map(|b| b.3)).unwrap_or(false);
        let has_il2p = !matches!(modem, Modem::Mpsk400 | Modem::Ardop);
        if !has_il2p && !matches!(self.il2p, None | Some(Il2pArg::Off)) {
            return Err(format!("{} has no IL2P: it corrects errors in its own way", modem.name()));
        }
        let w = width(modem, self.ardop_mode);
        let fits = |c: f32| c - w / 2.0 >= 100.0 && c + w / 2.0 <= 3_400.0;
        let centre = modem.fixed_hz().unwrap_or_else(|| {
            let given = self.centre.map(f32::from);
            let kept = band.map(|b| b.2).filter(|&c| fits(c)).or(setup.map(|s| s.1));
            given.or(kept).unwrap_or(1_700.0)
        });
        if !modem.fm_only() && !fits(centre) {
            return Err(format!(
                "{} is {w:.0} Hz wide: centred on {centre:.0} Hz it isn't all in the audio (100 to 3400 Hz)",
                modem.name()
            ));
        }
        let passband = self.passband(modem, side, centre, w)?;
        Ok(Tnc {
            passband,
            hpf: self.hpf.unwrap_or(false),
            lpf: LOW_PASSES
                .iter()
                .find(|l| match self.band_filter {
                    None | Some(BandFilter::None) => false,
                    Some(BandFilter::Auto) => mhz * 1e6 <= l.2,
                    Some(b) => b == l.0,
                })
                .map_or(0, |l| l.3),
            dial_hz: mhz * 1e6,
            side,
            modem,
            centre,
            il2p: match self.il2p {
                _ if !has_il2p => Il2p::Off,
                None if il2p => Il2p::Both,
                None | Some(Il2pArg::Off) => Il2p::Off,
                Some(Il2pArg::Receive) => Il2p::Receive,
                Some(Il2pArg::Both) => Il2p::Both,
                Some(Il2pArg::Only) => Il2p::Only,
            },
            il2p_crc: self.il2p_crc.unwrap_or(il2p),
            fx25: match self.fx25 {
                Some(Fx25Arg::Off) => Fx25::Off,
                None | Some(Fx25Arg::Receive) => Fx25::Receive,
                Some(Fx25Arg::Both) => Fx25::Both,
            },
        })
    }

    /// The receiver's passband: as a page's packet receiver has it (every modem's signal in it), or as wide as asked
    /// about the signal, which must fit, and the extra receivers beside it.
    fn passband(&self, modem: Modem, side: Side, centre: f32, width: f32) -> Result<(i32, i32), String> {
        let Some(bw) = self.bandwidth.map(f32::from) else {
            return Ok(match side {
                Side::Usb => (100, 3_300),
                Side::Lsb => (-3_300, -100),
                Side::Fm => match modem {
                    Modem::Ruh9600 => (-10_000, 10_000),
                    Modem::Ruh4800 => (-7_000, 7_000),
                    _ => (-7_500, 7_500),
                },
            });
        };
        let pairs = 2.0 * self.pairs as f32 * self.pair_spacing as f32;
        let need = match (side, modem) {
            (Side::Fm, Modem::Ruh9600) => 12_000.0,
            (Side::Fm, Modem::Ruh4800) => 6_000.0,
            // (its highest tone, on both sides of the carrier)
            (Side::Fm, _) => 2.0 * centre + width + pairs,
            _ => width + pairs,
        };
        if bw < need {
            let beside = if pairs > 0.0 && !modem.fm_only() { " with the receivers beside it" } else { "" };
            return Err(format!("{} needs a bandwidth of {need:.0} Hz at least{beside}", modem.name()));
        }
        if side != Side::Fm && bw > 6_000.0 {
            return Err("a sideband's bandwidth is 6000 Hz at most".into());
        }
        // (never past the carrier, to the other sideband)
        let (low, high) = ((centre - bw / 2.0).max(50.0) as i32, (centre + bw / 2.0) as i32);
        Ok(match side {
            Side::Usb => (low, high),
            Side::Lsb => (-high, -low),
            Side::Fm => ((-bw / 2.0) as i32, (bw / 2.0) as i32),
        })
    }

    /// The receiver's settings for it.
    pub fn receiver(&self, t: &Tnc) -> packet::rx::Settings {
        packet::rx::Settings {
            hz: t.centre,
            pairs: self.pairs,
            pair_hz: self.pair_spacing,
            emphasis: match self.emphasis {
                EmphasisArg::None => Emphasis::None,
                EmphasisArg::Db6 => Emphasis::Db6,
                EmphasisArg::Db12 => Emphasis::Db12,
                EmphasisArg::All => Emphasis::All,
            },
            bit_recovery: self.bit_recovery,
            fx25: t.fx25,
            il2p: t.il2p,
            il2p_crc: t.il2p_crc,
            il2p_keep: self.il2p_keep,
            dcd_threshold: self.dcd,
            ..packet::rx::Settings::new(t.modem)
        }
    }
}

/// The command line with a file's options ahead of its own, so that its own win.
fn with_file(given: &[String], text: &str) -> Vec<String> {
    let mut all = vec![given[0].clone()];
    // (an editor's byte order mark isn't an option's)
    for line in text.trim_start_matches('\u{feff}').lines() {
        // (a comment: a # that begins the line or follows a space; one within a password isn't)
        let end =
            line.char_indices().find(|&(i, c)| c == '#' && line[..i].chars().last().is_none_or(char::is_whitespace));
        let line = line[..end.map_or(line.len(), |e| e.0)].trim().trim_start_matches("--");
        if line.is_empty() {
            continue;
        }
        let at = line.find([' ', '\t', '=']).unwrap_or(line.len());
        let (name, value) = (&line[..at], line[at..].trim_start_matches([' ', '\t']).trim_start_matches('=').trim());
        all.push(if value.is_empty() { format!("--{name}") } else { format!("--{name}={value}") });
    }
    all.extend(given[1..].iter().cloned());
    all
}

pub fn list_modems() {
    for m in Modem::ALL {
        let on = match m {
            _ if m.fm_only() => "FM only",
            Modem::Afsk300
            | Modem::Afsk600
            | Modem::Bpsk300
            | Modem::Bpsk600
            | Modem::Mpsk400
            | Modem::Ardop
            | Modem::Qpsk600
            | Modem::Psk8_900 => "HF",
            _ => "HF where there's room, or VHF",
        };
        crate::out(&format!("{:<10} {:<17} {on}", m.id(), m.name()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn args(s: &str) -> Args {
        Args::try_parse_from(std::iter::once("x").chain(s.split_whitespace())).unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    #[test]
    fn the_command_line_is_sound() {
        Args::command().debug_assert();
    }

    #[test]
    fn a_band_sets_it_all_and_the_rest_can_be_set_otherwise() {
        let t = args("--band 40eu").tnc().unwrap();
        assert_eq!((t.dial_hz.round(), t.side, t.modem, t.centre), (7_049_450.0, Side::Usb, Modem::Afsk300, 850.0));
        assert_eq!((t.il2p, t.il2p_crc, t.fx25), (Il2p::Both, true, Fx25::Receive));
        let t = args("--band 40eu --il2p off --il2p-crc=false --centre 1000 --mode lsb").tnc().unwrap();
        assert_eq!((t.il2p, t.il2p_crc, t.centre, t.side), (Il2p::Off, false, 1_000.0, Side::Lsb));
        let t = args("--band 20").tnc().unwrap();
        assert_eq!((t.dial_hz.round(), t.side, t.il2p, t.centre), (14_105_000.0, Side::Lsb, Il2p::Off, 1_700.0));
        // A wide modem where the band's centre doesn't hold it; one where it does.
        assert_eq!(args("--band 40eu --setup bpsk1200-il2p").tnc().unwrap().centre, 1_500.0);
        assert_eq!(args("--band 40eu --setup bpsk300-il2p").tnc().unwrap().centre, 850.0);
        assert_eq!(args("--band 40eu --setup afsk300").tnc().unwrap().il2p, Il2p::Off);
    }

    #[test]
    fn the_receivers_bandwidth() {
        let p = |line: &str| args(line).tnc().map(|t| t.passband);
        assert_eq!((p("--band 40eu"), p("--band 20")), (Ok((100, 3_300)), Ok((-3_300, -100))));
        assert_eq!((p("-f 29.25 -M ruh9600"), p("-f 29.25 -M ruh4800")), (Ok((-10_000, 10_000)), Ok((-7_000, 7_000))));
        assert_eq!(p("-f 29.29 -M afsk1200 -m fm"), Ok((-7_500, 7_500)));
        assert_eq!((p("--band 40eu -w 600"), p("--band 20 -w 600")), (Ok((550, 1_150)), Ok((-2_000, -1_400))));
        assert_eq!(p("--band 40eu --bandwidth 3000"), Ok((50, 2_350)));
        assert_eq!(p("-f 29.29 -M afsk1200 -m fm -w 9000"), Ok((-4_500, 4_500)));
        assert_eq!(p("--band 40eu -w 740 --pairs 4").unwrap(), (480, 1_220));
        for bad in [
            "--band 40eu -w 400",
            "--band 40eu -w 600 --pairs 4",
            "--band 40eu -w 7000",
            "-f 29.25 -M ruh9600 -w 9000",
            "-f 29.29 -M afsk1200 -m fm -w 3000",
        ] {
            assert!(p(bad).is_err(), "{bad}");
        }
    }

    /// None unless asked for; "auto" the frequency's own low-pass, never the high-pass with it.
    #[test]
    fn the_radios_receive_filters() {
        let f = |line: &str| args(line).tnc().map(|t| (t.hpf, t.lpf)).unwrap();
        assert_eq!((f("--band 40eu"), f("--band 40eu --hpf")), ((false, 0), (true, 0)));
        for (band, pin) in [("80", 2), ("40eu", 4), ("40us", 4), ("30", 8), ("20", 8)] {
            assert_eq!(f(&format!("--band {band} --band-filter auto")), (false, pin), "{band}");
        }
        for (mhz, pin) in [("1.8", 1), ("5.3", 4), ("18.1", 16), ("21.1", 16), ("28.1", 32), ("29.7", 32), ("35", 0)] {
            assert_eq!(f(&format!("-f {mhz} --band-filter auto --hpf")), (true, pin), "{mhz}");
        }
        for (name, pin) in
            [("160", 1), ("80", 2), ("60-40", 4), ("40", 4), ("30-20", 8), ("17-15", 16), ("10", 32), ("none", 0)]
        {
            assert_eq!(f(&format!("--band 20 --band-filter {name} --hpf=false")), (false, pin), "{name}");
        }
    }

    #[test]
    fn a_frequency_of_ones_own() {
        let t = args("--freq 7.0475 --setup bpsk300-il2p").tnc().unwrap();
        assert_eq!(
            (t.modem, t.centre, t.il2p, t.il2p_crc, t.side),
            (Modem::Bpsk300, 1_500.0, Il2p::Both, true, Side::Usb)
        );
        let t = args("-f 29.25 -M ruh9600").tnc().unwrap();
        assert_eq!((t.side, t.modem), (Side::Fm, Modem::Ruh9600));
        assert_eq!(args("-f 14.1 -M ardop --centre 1000").tnc().unwrap().centre, 1_500.0);
        let t = args("-f 14.1 --il2p only --il2p-crc").tnc().unwrap();
        assert_eq!((t.il2p, t.il2p_crc), (Il2p::Only, true));
        assert!(!args("-f 14.1 --il2p receive").tnc().unwrap().il2p_crc);
        for bad in
            ["", "-M afsk300", "-f 29.25 -M ruh9600 -m usb", "-f 14 -M mpsk400 --il2p both", "-f 14 -M bpsk1200 -c 400"]
        {
            assert!(args(bad).tnc().is_err(), "{bad}");
        }
    }

    #[test]
    fn transmitting_is_asked_for_and_needs_its_drive() {
        let ok = |s: &str| Args::try_parse_from(std::iter::once("x").chain(s.split_whitespace())).is_ok();
        assert!(!args("--band 20").transmit);
        assert!(args("--band 20 --transmit").tnc().is_err() && args("--band 20").tnc().is_ok());
        assert!(args("--transmit --drive 3").transmit && !args("--transmit --drive 3 --transmit=false").transmit);
        assert!(ok("--band 20 --transmit --drive 12 --level -3"));
        assert!(!ok("--band 20 --transmit --drive 16"));
    }

    /// What the file has can be set otherwise on the command line, all of it.
    #[test]
    fn a_file_and_the_command_line_together() {
        let with = |text: &str, line: &str| {
            let given: Vec<String> = std::iter::once("x").chain(line.split_whitespace()).map(String::from).collect();
            Args::try_parse_from(with_file(&given, text)).unwrap_or_else(|e| panic!("{text} / {line}: {e}"))
        };
        let a = with("\u{feff}band 20\r\ndrive 5\t# low\r\nil2p-crc  # crc\r\n", "--transmit");
        assert_eq!((a.band, a.drive, a.transmit, a.il2p_crc), (Some(Band::M20), Some(5), true, Some(true)));
        let a = with("quiet\nsession Club # mine\ntransmit # send\n", "-v --session Home --transmit=false");
        assert_eq!((a.quiet, a.verbose, a.session.as_deref(), a.transmit), (false, true, Some("Home"), false));
        let a = with("verbose\nsession Home\n", "-q");
        assert_eq!((a.quiet, a.verbose, a.session.as_deref()), (true, false, Some("Home")));
    }

    #[test]
    fn a_file_has_the_same_options_and_the_command_line_wins() {
        let text = "# packet\n\nserver = https://hl2trx.local\nband 40eu   # Europe\n--il2p-crc=false\ntransmit\ndrive\t12\nsession My station\npassword a#b\nil2p-keep\n";
        let given: Vec<String> = ["x", "--config", "f", "--drive", "9"].map(String::from).into();
        let a = Args::try_parse_from(with_file(&given, text)).unwrap();
        assert_eq!((a.server.as_str(), a.band, a.il2p_crc), ("https://hl2trx.local", Some(Band::M40Eu), Some(false)));
        assert_eq!((a.transmit, a.drive, a.il2p_keep), (true, Some(9), true));
        assert_eq!((a.session.as_deref(), a.password.as_deref()), (Some("My station"), Some("a#b")));
    }
}
