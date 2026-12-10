//! CW: Morse code for text, as key-down/key-up runs in 48 kHz samples (PARIS timing: a dit is 1.2 / wpm s; one dit
//! between elements, three between characters, seven between words). Prosigns are written in angle brackets
//! (`<AR>`, `<SK>`, `<BT>`): their letters run together without the gap between characters.

pub const RATE: f64 = 48_000.0;

/// The code for a character: `.` and `-`; None for characters CW has no code for (skipped).
pub fn code(c: char) -> Option<&'static str> {
    Some(match c.to_ascii_uppercase() {
        'A' => ".-",
        'B' => "-...",
        'C' => "-.-.",
        'D' => "-..",
        'E' => ".",
        'F' => "..-.",
        'G' => "--.",
        'H' => "....",
        'I' => "..",
        'J' => ".---",
        'K' => "-.-",
        'L' => ".-..",
        'M' => "--",
        'N' => "-.",
        'O' => "---",
        'P' => ".--.",
        'Q' => "--.-",
        'R' => ".-.",
        'S' => "...",
        'T' => "-",
        'U' => "..-",
        'V' => "...-",
        'W' => ".--",
        'X' => "-..-",
        'Y' => "-.--",
        'Z' => "--..",
        '0' => "-----",
        '1' => ".----",
        '2' => "..---",
        '3' => "...--",
        '4' => "....-",
        '5' => ".....",
        '6' => "-....",
        '7' => "--...",
        '8' => "---..",
        '9' => "----.",
        '.' => ".-.-.-",
        ',' => "--..--",
        '?' => "..--..",
        '/' => "-..-.",
        '=' => "-...-",
        '+' => ".-.-.",
        '-' => "-....-",
        '(' => "-.--.",
        ')' => "-.--.-",
        '\'' => ".----.",
        '!' => "-.-.--",
        ':' => "---...",
        ';' => "-.-.-.",
        '"' => ".-..-.",
        '@' => ".--.-.",
        '&' => ".-...",
        _ => return None,
    })
}

/// One dit, samples.
pub fn dit(wpm: f32) -> u64 {
    (1.2 / wpm.clamp(5.0, 60.0) as f64 * RATE).round() as u64
}

/// The next character of `text` as key runs: (down, samples) pairs, the last always up (the gap after it). A word
/// space is a run up of seven dits less the three already after the character before. Returns how many chars
/// were used (a prosign `<..>` is one unit; an unknown character is skipped).
pub fn next(text: &[char], wpm: f32) -> (Vec<(bool, u64)>, usize) {
    let d = dit(wpm);
    let Some(&c) = text.first() else { return (vec![], 0) };
    if c == ' ' || c == '\n' {
        return (vec![(false, 4 * d)], 1);
    }
    // A prosign: the letters' elements with no character gaps.
    let (letters, used): (Vec<char>, usize) = if c == '<' {
        match text.iter().position(|&x| x == '>') {
            Some(e) => (text[1..e].to_vec(), e + 1),
            None => (vec![], 1),
        }
    } else {
        (vec![c], 1)
    };
    let mut runs = Vec::new();
    for e in letters.iter().filter_map(|&l| code(l)).flat_map(|s| s.chars()) {
        runs.push((true, if e == '-' { 3 * d } else { d }));
        runs.push((false, d));
    }
    if let Some(last) = runs.last_mut() {
        last.1 = 3 * d;
    }
    (runs, used)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn total(text: &str, wpm: f32) -> u64 {
        let t: Vec<char> = text.chars().collect();
        let mut i = 0;
        let mut n = 0;
        while i < t.len() {
            let (r, used) = next(&t[i..], wpm);
            n += r.iter().map(|x| x.1).sum::<u64>();
            i += used;
        }
        n
    }

    /// "PARIS " is 50 dits: at 20 wpm, 3 s.
    #[test]
    fn paris_is_fifty_dits() {
        let d = dit(20.0);
        assert_eq!(d, 2_880);
        assert_eq!(total("PARIS ", 20.0), 50 * d);
    }

    #[test]
    fn elements_and_gaps() {
        let (r, used) = next(&['K'], 20.0);
        let d = dit(20.0);
        assert_eq!(used, 1);
        assert_eq!(r, vec![(true, 3 * d), (false, d), (true, d), (false, d), (true, 3 * d), (false, 3 * d)]);
    }

    #[test]
    fn prosigns_run_together_and_unknowns_are_skipped() {
        let t: Vec<char> = "<AR>".chars().collect();
        let (r, used) = next(&t, 20.0);
        assert_eq!(used, 4);
        assert_eq!(r.iter().filter(|x| x.0).count(), 5); // .-.-.
        let (r, used) = next(&['~'], 20.0);
        assert!(r.is_empty() && used == 1);
        assert_eq!(code('a'), code('A'));
    }
}
