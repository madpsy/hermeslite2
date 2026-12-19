//! Calls as the skimmer reads them, ported: who sent an FT8 or FT4 message and the locator they gave (its
//! ft8_message.cpp, itself the receiver project's parser.go), and the station's own call, never reported (its callsign.cpp).

use regex::Regex;
use std::sync::LazyLock;

/// Who sent an FT message, and the locator they gave. By position, never by what a word looks like alone:
///   CQ MM3NDH IO86        MM3NDH, IO86
///   CQ DX DL9SFE JN48     DL9SFE, JN48 (after a contest word or a non-call)
///   SV3AUW MM3NDH IO86    MM3NDH, IO86 (the second word sends)
///   SV3AUW MM3NDH R-15    MM3NDH, none
///   F5RRS <...0556> -09   none: a hash not resolved
///   <PA1GLD> DP75BAC 73   DP75BAC
///   K1ABC RR73; W9XYZ <KH1/KH7Z> -08   KH1/KH7Z (a DXpedition's fox)
#[derive(Debug, Default, PartialEq)]
pub struct Sender {
    /// "" if none: the brackets of a resolved hash taken off.
    pub call: String,
    /// 4 characters, or "".
    pub locator: String,
}

/// As parser.go: an optional prefix (a visitor's), a call, an optional suffix. After the digit up to seven characters:
/// special event calls (HB9SPACE, GB2025ROSE) run longer than everyday ones.
static CALL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("^([A-Z0-9]{1,4}/)?[A-Z0-9]{1,3}[0-9][A-Z0-9]{0,6}[A-Z](/[A-Z0-9]{1,4})?$").unwrap());

/// Words after CQ that are not the caller (CQ DX ..., CQ TEST ...).
fn contest_word(w: &str) -> bool {
    ["DX", "NA", "SA", "EU", "AF", "AS", "OC", "FD", "WW", "TEST"].contains(&w)
}

/// Go's strings.Fields: split on runs of white space.
fn fields(s: &str) -> Vec<&str> {
    s.split([' ', '\t', '\n', '\x0b', '\x0c', '\r']).filter(|w| !w.is_empty()).collect()
}

/// Go's strings.Trim(call, "<>"): every < and > off both ends.
pub fn normalize_call(call: &str) -> &str {
    call.trim_matches(|c| c == '<' || c == '>')
}

/// Shaped like a call, either compound form too (TJ1GD/P, OZ/DG1ATN), special event calls' long suffixes too
/// (HB9SPACE); brackets around it ignored, any case.
pub fn valid_call(s: &str) -> bool {
    let c = normalize_call(s).to_ascii_uppercase();
    if c.len() < 3 || c.len() > 15 {
        return false;
    }
    CALL.is_match(&c)
}

/// A 4-character locator in capitals, none in the RR field (RR73's), not R+nn or R-nn.
pub fn valid_ft_locator(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 4 {
        return false;
    }
    if s.starts_with("RR") || s.starts_with("R-") || s.starts_with("R+") {
        return false;
    }
    (b'A'..=b'R').contains(&b[0]) && (b'A'..=b'R').contains(&b[1]) && b[2].is_ascii_digit() && b[3].is_ascii_digit()
}

pub fn extract_sender(message: &str) -> Sender {
    let f = fields(message);
    let mut out = Sender::default();
    if f.len() < 2 {
        return out;
    }
    let (mut call_at, mut loc_at, mut has_loc) = (1, 2, true);
    if f[0] == "CQ" || f[0] == "CQ_" {
        // CQ DX X ..., or CQ followed by anything not a call (CQ VK LA2JKA): the caller is the word after it.
        if f.len() >= 3 && (contest_word(&f[1].to_ascii_uppercase()) || !valid_call(f[1])) {
            call_at = 2;
            loc_at = 3;
        }
    } else if f.len() >= 4 && f[1] == "RR73;" {
        // A DXpedition's fox ending one QSO and starting the next, "K1ABC RR73; W9XYZ <KH1/KH7Z> -08": the fox is
        // the fourth word, no locator.
        call_at = 3;
        has_loc = false;
    }
    // Anything else, "<...> X" included: the second word sends.
    if f.len() > call_at && valid_call(f[call_at]) {
        out.call = normalize_call(f[call_at]).to_string();
    }
    if has_loc && f.len() > loc_at && valid_ft_locator(f[loc_at]) {
        out.locator = f[loc_at].to_string();
    }
    out
}

/// The call upper-cased, its <> and -suffix gone.
fn bare(call: &str) -> String {
    let mut c = String::new();
    for ch in call.chars() {
        if ch == '<' || ch == '>' || ch == ' ' {
            continue;
        }
        if ch == '-' {
            break;
        }
        c.push(ch.to_ascii_uppercase());
    }
    c
}

/// A call as its station: upper-cased, without FT's <> around a hashed call or a skimmer's -# after it, and of its
/// '/'-parts the longest (MM3NDH-#, MM3NDH/P and EA8/MM3NDH are all MM3NDH).
pub fn base_call(call: &str) -> String {
    let c = bare(call);
    let mut best = "";
    for part in c.split('/') {
        if part.len() > best.len() {
            best = part;
        }
    }
    best.to_string()
}

/// The station's own calls, whose spots are never sent anywhere: a station hears itself when it transmits,
/// strongly and on its harmonics too.
#[derive(Default)]
pub struct OwnCalls {
    bases: Vec<String>,
}

impl OwnCalls {
    /// These calls, as base_call() has them; N0CALL and empty ones left out.
    pub fn new(calls: &[&str]) -> OwnCalls {
        let mut bases: Vec<String> = Vec::new();
        for c in calls {
            let b = base_call(c);
            if b.is_empty() || b == "N0CALL" || bases.contains(&b) {
                continue;
            }
            bases.push(b);
        }
        OwnCalls { bases }
    }

    /// True if `call`, or any '/'-part of it, is one of them (MM3NDH/P, EA8/MM3NDH, <MM3NDH> for MM3NDH-#).
    pub fn has(&self, call: &str) -> bool {
        if self.bases.is_empty() {
            return false;
        }
        bare(call).split('/').any(|p| !p.is_empty() && self.bases.iter().any(|b| b == p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(call: &str, locator: &str) -> Sender {
        Sender { call: call.into(), locator: locator.into() }
    }

    #[test]
    fn senders_as_the_skimmer_reads_them() {
        assert_eq!(extract_sender("CQ MM3NDH IO86"), s("MM3NDH", "IO86"));
        assert_eq!(extract_sender("CQ DX DL9SFE JN48"), s("DL9SFE", "JN48"));
        assert_eq!(extract_sender("CQ VK LA2JKA JP50"), s("LA2JKA", "JP50"));
        assert_eq!(extract_sender("CQ_ POTA K1ABC FN42"), s("K1ABC", "FN42"));
        assert_eq!(extract_sender("SV3AUW MM3NDH IO86"), s("MM3NDH", "IO86"));
        assert_eq!(extract_sender("SV3AUW MM3NDH R-15"), s("MM3NDH", ""));
        assert_eq!(extract_sender("SV3AUW MM3NDH RR73"), s("MM3NDH", ""));
        assert_eq!(extract_sender("SV3AUW MM3NDH R+05"), s("MM3NDH", ""));
        assert_eq!(extract_sender("F5RRS <...0556> -09"), s("", ""));
        assert_eq!(extract_sender("<PA1GLD> DP75BAC 73"), s("DP75BAC", ""));
        assert_eq!(extract_sender("K1ABC RR73; W9XYZ <KH1/KH7Z> -08"), s("KH1/KH7Z", ""));
        assert_eq!(extract_sender("SV3AUW <TJ1GD/P> IO86"), s("TJ1GD/P", "IO86"));
        assert_eq!(extract_sender("SV3AUW HB9SPACE JN36"), s("HB9SPACE", "JN36"));
        assert_eq!(extract_sender("SV3AUW mm3ndh io86"), s("mm3ndh", ""), "a locator in capitals only");
        assert_eq!(extract_sender("CQ"), s("", ""));
        assert_eq!(extract_sender("TNX 73 GL"), s("", ""));
        assert_eq!(extract_sender(""), s("", ""));
    }

    #[test]
    fn calls_and_locators_shaped_as_the_skimmer_has_them() {
        for c in ["K1ABC", "TJ1GD/P", "OZ/DG1ATN", "HB9SPACE", "GB2025ROSE", "<PA1GLD>", "e7a"] {
            assert!(valid_call(c), "{c}");
        }
        for c in ["CQ", "DX", "73", "RR73", "K1", "ABCDEFGHIJKLMNOP", "<...>", "1234"] {
            assert!(!valid_call(c), "{c}");
        }
        assert!(valid_ft_locator("IO86"));
        assert!(!valid_ft_locator("RR73"));
        assert!(!valid_ft_locator("RR12"));
        assert!(!valid_ft_locator("io86"));
        assert!(!valid_ft_locator("IO86ha"));
    }

    #[test]
    fn our_own_call_in_any_of_its_forms() {
        assert_eq!(base_call("MM3NDH-#"), "MM3NDH");
        assert_eq!(base_call("ea8/mm3ndh"), "MM3NDH");
        assert_eq!(base_call("<MM3NDH/P>"), "MM3NDH");
        let own = OwnCalls::new(&["MM3NDH", "N0CALL", ""]);
        for c in ["MM3NDH", "MM3NDH/P", "EA8/MM3NDH", "<MM3NDH>", "mm3ndh-1"] {
            assert!(own.has(c), "{c}");
        }
        assert!(!own.has("MM3NDX"));
        assert!(!own.has("N0CALL"));
        assert!(!OwnCalls::new(&["N0CALL"]).has("N0CALL"));
    }
}
