//! MIDI from a controller plugged into the server computer: what goes on to the page (web/src/engine/controllers.ts
//! fromMidi reads it, as from the page's own Web MIDI): notes on and off, control changes, pitch bend. Clock, active
//! sensing, system exclusive and the rest stay here (they would only flood the link).

/// Whether a message is one the page binds.
pub fn forward(m: &[u8]) -> bool {
    let Some(&st) = m.first() else { return false };
    matches!(st & 0xf0, 0x80 | 0x90 | 0xb0 | 0xe0) && m.len() >= 3 && m[1] < 0x80 && m[2] < 0x80
}

/// A message as a control the page may bind to PTT: its name ("note:<ch>:<n>", "cc:<ch>:<n>", channels from 1, as
/// the page names them) and whether it's down (a note on with a velocity; a CC at 64 or more, as the page reads a
/// button's).
pub fn control(m: &[u8]) -> Option<(String, bool)> {
    if !forward(m) {
        return None;
    }
    let ch = (m[0] & 0x0f) + 1;
    match m[0] & 0xf0 {
        0x90 => Some((format!("note:{ch}:{}", m[1]), m[2] > 0)),
        0x80 => Some((format!("note:{ch}:{}", m[1]), false)),
        0xb0 => Some((format!("cc:{ch}:{}", m[1]), m[2] >= 64)),
        _ => None,
    }
}

/// A port worth opening: not the system's own loopback, nor this server's.
pub fn wanted(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    !(n.contains("midi through") || n.contains("hl2trx"))
}

/// A port's name as kept: ALSA's client and port numbers after it ("… 20:0") dropped, as they change with the order
/// things are plugged in.
pub fn name(port: &str) -> String {
    let t = port.trim_end();
    match t.rsplit_once(' ') {
        Some((head, tail))
            if tail.split(':').count() == 2
                && tail
                    .split(':')
                    .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())) =>
        {
            head.to_string()
        }
        _ => t.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_notes_ccs_and_pitch_bend_only() {
        assert!(forward(&[0x90, 36, 100]));
        assert!(forward(&[0x81, 36, 0]));
        assert!(forward(&[0xb3, 21, 65]));
        assert!(forward(&[0xe0, 0x7f, 0x7f]));
        assert!(!forward(&[0xf8]), "clock");
        assert!(!forward(&[0xfe]), "active sensing");
        assert!(!forward(&[0xf0, 0x7e, 0x7f, 0xf7]), "sysex");
        assert!(!forward(&[0xc0, 5]), "program change");
        assert!(!forward(&[0xb0, 21]), "short");
        assert!(!forward(&[0xb0, 0x90, 1]), "a data byte with its top bit set");
        assert!(!forward(&[]));
    }

    #[test]
    fn names_controls_as_the_page_does() {
        assert_eq!(control(&[0x90, 36, 100]), Some(("note:1:36".into(), true)));
        assert_eq!(control(&[0x91, 36, 0]), Some(("note:2:36".into(), false)));
        assert_eq!(control(&[0x8f, 36, 64]), Some(("note:16:36".into(), false)));
        assert_eq!(control(&[0xb0, 64, 127]), Some(("cc:1:64".into(), true)));
        assert_eq!(control(&[0xb0, 64, 63]), Some(("cc:1:64".into(), false)));
        assert_eq!(control(&[0xe0, 0, 64]), None);
        assert_eq!(control(&[0xf8]), None);
    }

    #[test]
    fn leaves_loopbacks_alone() {
        assert!(!wanted("Midi Through:Midi Through Port-0 14:0"));
        assert!(!wanted("hl2trx"));
        assert!(wanted("DJControl Compact:DJControl Compact MIDI 1 20:0"));
        assert_eq!(
            name("DJControl Compact:DJControl Compact MIDI 1 20:0"),
            "DJControl Compact:DJControl Compact MIDI 1"
        );
        assert_eq!(name("Launch Control XL"), "Launch Control XL");
        assert_eq!(name("Pad 2"), "Pad 2");
    }
}
