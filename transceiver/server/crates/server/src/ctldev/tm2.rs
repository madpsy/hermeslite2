//! The ELAD TM-2's reports, read as the page reads them (web/src/engine/tm2.ts; the test vectors, produced by
//! Tmate2_C's own code, are both's): 9 bytes, [0] 0x01, then little-endian 16-bit positions of the main knob, E2 and
//! E1, then 9 buttons, active low (bits 0..5 F1..F6, 6 the main knob's push, 7 E2's, 8 E1's). Its output report (ID
//! 0) is 43 bytes: every segment, the LEDs, the backlight; the page draws it, the server only passes it on and blanks
//! it when the device is let go. Here only what the server keys from (a key bound to PTT) is read.

pub const VENDOR: u16 = 0x1721;
pub const PRODUCT: u16 = 0x0614;
pub const INPUT_LEN: usize = 9;
pub const OUTPUT_LEN: usize = 43;
pub const BUTTONS: u32 = 0x1ff;

/// A key's bit in the pressed word (set: down), by the control's name in CtlPttInput ("tm2:f1").
pub fn bit(control: &str) -> Option<u32> {
    let n = match control.strip_prefix("tm2:")? {
        "f1" => 0,
        "f2" => 1,
        "f3" => 2,
        "f4" => 3,
        "f5" => 4,
        "f6" => 5,
        "main" => 6,
        "e2" => 7,
        "e1" => 8,
        _ => return None,
    };
    Some(1 << n)
}

/// The keys down (bit set: down).
pub fn pressed(b: &[u8]) -> Option<u32> {
    if b.len() < INPUT_LEN || b[0] != 0x01 {
        return None;
    }
    Some(!(b[7] as u32 | (b[8] as u32) << 8) & BUTTONS)
}

/// The report with the keys the server keys from shown released.
pub fn strip(b: &[u8], mask: u32) -> Vec<u8> {
    let mut v = b.to_vec();
    if v.len() >= INPUT_LEN && v[0] == 0x01 {
        v[7] |= (mask & 0xff) as u8;
        v[8] |= ((mask >> 8) & 0x01) as u8;
    }
    v
}

/// The display blank, its LEDs and backlight off.
pub fn blank() -> Vec<u8> {
    vec![0u8; OUTPUT_LEN]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    struct Input {
        name: String,
        hex: String,
        pressed: Vec<u8>,
    }
    #[derive(serde::Deserialize)]
    struct Vectors {
        inputs: Vec<Input>,
    }

    fn bytes(hex: &str) -> Vec<u8> {
        hex.split(' ').map(|h| u8::from_str_radix(h, 16).unwrap()).collect()
    }

    #[test]
    fn reads_the_vectors_the_page_reads() {
        let v: Vectors = serde_json::from_str(include_str!("../../../../../web/src/engine/tm2.vectors.json")).unwrap();
        assert!(v.inputs.len() >= 5);
        // (the vectors list the keys as f1..f6, main, e1, e2)
        let order = [
            "tm2:f1", "tm2:f2", "tm2:f3", "tm2:f4", "tm2:f5", "tm2:f6", "tm2:main", "tm2:e1", "tm2:e2",
        ];
        for t in v.inputs {
            let p = pressed(&bytes(&t.hex)).unwrap();
            let got: Vec<u8> = order.iter().map(|c| (p & bit(c).unwrap() != 0) as u8).collect();
            assert_eq!(got, t.pressed, "{}", t.name);
        }
        assert_eq!(pressed(&[2, 0, 0, 0, 0, 0, 0, 0xff, 1]), None);
    }

    #[test]
    fn strips_the_keys_the_server_keys_from() {
        let b = [1, 5, 0, 0, 0, 0, 0, 0xdf, 0x00];
        assert_eq!(pressed(&b), Some(0x20 | 0x100));
        let s = strip(&b, bit("tm2:f6").unwrap() | bit("tm2:e1").unwrap());
        assert_eq!(pressed(&s), Some(0));
        assert_eq!(s[1], 5);
        assert_eq!(bit("tm2:f7"), None);
        assert_eq!(blank().len(), OUTPUT_LEN);
    }
}
