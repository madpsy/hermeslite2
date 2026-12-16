//! The Icom RC-28's reports, read as the page reads them (web/src/engine/rc28.ts; the test vectors are both's): 32
//! bytes, no report ID: [0] 0x01, [1] the dial's counts, [3] its direction (1 clockwise, 2 anticlockwise), [5] the
//! buttons, active low (bit 0 TX, bit 1 F1, bit 2 F2). Its output report: [0x01][the LEDs, active low: TX, F1, F2,
//! Link] (0x0F all off), or [0x02] to ask its firmware's version. The protocol is the one FlexRC-28 took from a USB
//! capture. Here only what the server keys from (a button bound to PTT) is read; the rest goes on to the page.

pub const VENDOR: u16 = 0x0c26;
pub const PRODUCT: u16 = 0x001e;
pub const REPORT_LEN: usize = 32;
pub const BUTTONS: u8 = 0x07;

/// The buttons' bits in the pressed word (set: down), by the control's name in CtlPttInput ("rc28:ptt").
pub fn bit(control: &str) -> Option<u32> {
    match control {
        "rc28:ptt" => Some(1),
        "rc28:f1" => Some(2),
        "rc28:f2" => Some(4),
        _ => None,
    }
}

/// The buttons down (bit set: down), from a state report; None for anything else (the firmware's answer).
pub fn pressed(b: &[u8]) -> Option<u32> {
    if b.len() < 6 || b[0] != 0x01 {
        return None;
    }
    Some((!b[5] & BUTTONS) as u32)
}

/// The report with the buttons the server keys from shown released (their bits set: active low).
pub fn strip(b: &[u8], mask: u32) -> Vec<u8> {
    let mut v = b.to_vec();
    if v.len() >= 6 && v[0] == 0x01 {
        v[5] |= (mask as u8) & BUTTONS;
    }
    v
}

/// The LEDs all off (a device let go, the server stopping).
pub fn dark() -> Vec<u8> {
    let mut r = vec![0u8; REPORT_LEN];
    r[0] = 0x01;
    r[1] = 0x0f;
    r
}

/// The firmware query (it answers [0x02] then text: a sign it's alive).
pub fn query() -> Vec<u8> {
    let mut r = vec![0u8; REPORT_LEN];
    r[0] = 0x02;
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    struct Input {
        name: String,
        hex: String,
        buttons: u8,
    }
    #[derive(serde::Deserialize)]
    struct Vectors {
        inputs: Vec<Input>,
        firmware: Firmware,
    }
    #[derive(serde::Deserialize)]
    struct Firmware {
        hex: String,
    }

    fn bytes(hex: &str) -> Vec<u8> {
        hex.split(' ').map(|h| u8::from_str_radix(h, 16).unwrap()).collect()
    }

    #[test]
    fn reads_the_vectors_the_page_reads() {
        let v: Vectors = serde_json::from_str(include_str!("../../../../../web/src/engine/rc28.vectors.json")).unwrap();
        assert!(v.inputs.len() >= 5);
        for t in v.inputs {
            assert_eq!(
                pressed(&bytes(&t.hex)),
                Some((!t.buttons & BUTTONS) as u32),
                "{}",
                t.name
            );
        }
        assert_eq!(pressed(&bytes(&v.firmware.hex)), None);
        assert_eq!(pressed(&[1, 2, 3]), None);
    }

    #[test]
    fn strips_the_buttons_the_server_keys_from() {
        let mut b = vec![0u8; 32];
        b[0] = 1;
        b[1] = 4;
        b[3] = 1;
        b[5] = 0x04; // TX and F1 down
        assert_eq!(pressed(&b), Some(3));
        let s = strip(&b, bit("rc28:ptt").unwrap());
        assert_eq!(pressed(&s), Some(2));
        assert_eq!(s[1], 4, "the dial is kept");
        assert_eq!(bit("rc28:nope"), None);
        assert_eq!(&dark()[..2], &[1, 0x0f]);
        assert_eq!(query()[0], 2);
    }
}
