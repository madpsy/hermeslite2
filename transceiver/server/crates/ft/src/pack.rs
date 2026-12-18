//! WSJT-X's 77-bit messages: packjt77.f90 with its grammar and schema (lib/77bit at 567ad29ce), as genft8.f90 and
//! genft4.f90 reach it on the transmit side.
//!
//! The packer tries the message types in WSJT-X's fixed order (DXpedition 0.1, Field Day 0.3/0.4, telemetry 0.5,
//! WSPR 0.6, standard 1/2, RTTY contest 3, nonstandard call 4, EU VHF 5), each candidate taken only when the
//! packed bits unpack to the words that were typed (hashed calls resolved from the calls the candidate itself
//! names); then exactly representable free text; then free text cut to its first 13 characters. What goes out is
//! what the bits unpack to, `<...>` resolved from the calls the packer has already sent in full: WSJT-X's hash
//! tables, which [`Packer`] keeps.
//!
//! Strings are Fortran's: fixed-length byte arrays, blank padded, compared ignoring trailing blanks, indexed from
//! 1 (`ch`, `sub`, `index`), so the code reads beside the reference line for line. Messages are bytes: anything
//! outside the alphabets is rejected as WSJT-X rejects it.

use std::fmt;

const NSEC: usize = 86;
const NUSCAN: usize = 171;
const WSPR_NZZZ: i32 = 46656;
const NTOKENS: i32 = 2063592;
const MAX22: i32 = 4194304;
const MAXGRID4: i32 = 32400;
const MAXHASH: usize = 1000;
const M28: i64 = 268435455;
const BASE36: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const BASE38: &[u8] = b" 0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ/";
const TEXT_ALPHABET: &[u8] = b" 0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ+-./?";

const ARRL_SECTIONS: [&[u8]; NSEC] = [
    b"AB ", b"AK ", b"AL ", b"AR ", b"AZ ", b"BC ", b"CO ", b"CT ", b"DE ", b"EB ", b"EMA", b"ENY", b"EPA", b"EWA",
    b"GA ", b"GH ", b"IA ", b"ID ", b"IL ", b"IN ", b"KS ", b"KY ", b"LA ", b"LAX", b"NS ", b"MB ", b"MDC", b"ME ",
    b"MI ", b"MN ", b"MO ", b"MS ", b"MT ", b"NC ", b"ND ", b"NE ", b"NFL", b"NH ", b"NL ", b"NLI", b"NM ", b"NNJ",
    b"NNY", b"TER", b"NTX", b"NV ", b"OH ", b"OK ", b"ONE", b"ONN", b"ONS", b"OR ", b"ORG", b"PAC", b"PR ", b"QC ",
    b"RI ", b"SB ", b"SC ", b"SCV", b"SD ", b"SDG", b"SF ", b"SFL", b"SJV", b"SK ", b"SNJ", b"STX", b"SV ", b"TN ",
    b"UT ", b"VA ", b"VI ", b"VT ", b"WCF", b"WI ", b"WMA", b"WNY", b"WPA", b"WTX", b"WV ", b"WWA", b"WY ", b"DX ",
    b"PE ", b"NB ",
];

const RTTY_STATES: [&[u8]; 72] = [
    b"AL ", b"AK ", b"AZ ", b"AR ", b"CA ", b"CO ", b"CT ", b"DE ", b"FL ", b"GA ", b"HI ", b"ID ", b"IL ", b"IN ",
    b"IA ", b"KS ", b"KY ", b"LA ", b"ME ", b"MD ", b"MA ", b"MI ", b"MN ", b"MS ", b"MO ", b"MT ", b"NE ", b"NV ",
    b"NH ", b"NJ ", b"NM ", b"NY ", b"NC ", b"ND ", b"OH ", b"OK ", b"OR ", b"PA ", b"RI ", b"SC ", b"SD ", b"TN ",
    b"TX ", b"UT ", b"VT ", b"VA ", b"WA ", b"WV ", b"WI ", b"WY ", b"NB ", b"NS ", b"QC ", b"ON ", b"MB ", b"SK ",
    b"AB ", b"BC ", b"NWT", b"NF ", b"LB ", b"NU ", b"YT ", b"PEI", b"DC ", b"DR ", b"FR ", b"GD ", b"GR ", b"OV ",
    b"ZH ", b"ZL ",
];

// ---------------------------------------------------------------- Fortran strings

type S = Vec<u8>;
type Call = [u8; 13];

fn blank(n: usize) -> S {
    vec![b' '; n]
}

fn len_trim(s: &[u8]) -> usize {
    s.iter().rposition(|&c| c != b' ').map_or(0, |i| i + 1)
}

fn trim(s: &[u8]) -> &[u8] {
    &s[..len_trim(s)]
}

/// a .eq. b: the shorter blank padded.
fn feq(a: &[u8], b: &[u8]) -> bool {
    let n = a.len().max(b.len());
    (0..n).all(|i| a.get(i).copied().unwrap_or(b' ') == b.get(i).copied().unwrap_or(b' '))
}

/// d = v: cut or blank padded to d's length.
fn set(d: &mut [u8], v: &[u8]) {
    let k = v.len().min(d.len());
    d[..k].copy_from_slice(&v[..k]);
    d[k..].fill(b' ');
}

/// A character(len=n) variable set to v.
fn fix(v: &[u8], n: usize) -> S {
    let mut d = blank(n);
    set(&mut d, v);
    d
}

/// d(i:j) = v
fn put(d: &mut [u8], i: usize, j: usize, v: &[u8]) {
    if j >= i {
        set(&mut d[i - 1..j], v);
    }
}

/// s(i:i)
fn ch(s: &[u8], i: usize) -> u8 {
    s[i - 1]
}

/// s(i:j), empty when j < i.
fn sub(s: &[u8], i: usize, j: usize) -> &[u8] {
    if j < i { &[] } else { &s[i - 1..j] }
}

/// index(s, c): 1-based, 0 when absent.
fn indexc(s: &[u8], c: u8) -> usize {
    s.iter().position(|&x| x == c).map_or(0, |i| i + 1)
}

fn adjustl(s: &[u8]) -> S {
    let k = s.iter().position(|&c| c != b' ').unwrap_or(s.len());
    fix(&s[k..], s.len())
}

fn adjustr(s: &[u8]) -> S {
    let n = len_trim(s);
    let mut r = blank(s.len());
    r[s.len() - n..].copy_from_slice(&s[..n]);
    r
}

/// write(c, '(iw.m)') v: right justified, at least m digits, asterisks when it does not fit.
fn fmt_i(v: i64, w: usize, m: usize) -> S {
    let s = format!("{}{:0m$}", if v < 0 { "-" } else { "" }, v.unsigned_abs());
    if s.len() > w {
        return vec![b'*'; w];
    }
    let mut r = blank(w);
    r[w - s.len()..].copy_from_slice(s.as_bytes());
    r
}

fn to13(s: &[u8]) -> Call {
    let mut c = [b' '; 13];
    set(&mut c, s);
    c
}

/// Fortran's nint on a default real.
fn nint(x: f32) -> i32 {
    x.round() as i32
}

fn is_digit(c: u8) -> bool {
    c.is_ascii_digit()
}

fn is_upper(c: u8) -> bool {
    c.is_ascii_uppercase()
}

// ---------------------------------------------------------------- grammar (packjt77_grammar.f90)

fn rtty_multiplier(i: usize) -> S {
    if i <= 72 {
        RTTY_STATES[i - 1].to_vec()
    } else {
        format!("X{:02}", i - 72).into_bytes()
    }
}

fn arrl_section_index(section: &[u8]) -> i32 {
    if section.len() < 3 {
        return -1;
    }
    (1..=NSEC)
        .find(|&i| feq(ARRL_SECTIONS[i - 1], sub(section, 1, 3)))
        .map_or(-1, |i| i as i32)
}

fn arrl_section_name(isec: i32) -> S {
    if (1..=NSEC as i32).contains(&isec) {
        ARRL_SECTIONS[isec as usize - 1].to_vec()
    } else {
        b"   ".to_vec()
    }
}

fn rtty_multiplier_index(m: &[u8]) -> i32 {
    if m.len() < 3 {
        return -1;
    }
    (1..=NUSCAN)
        .find(|&i| feq(&rtty_multiplier(i), sub(m, 1, 3)))
        .map_or(-1, |i| i as i32)
}

fn rtty_multiplier_name(imult: i32) -> S {
    if (1..=NUSCAN as i32).contains(&imult) {
        rtty_multiplier(imult as usize)
    } else {
        b"   ".to_vec()
    }
}

fn report_index_from_snr(isnr: i32) -> i32 {
    if !(-50..=50).contains(&isnr) {
        return -1;
    }
    // irpt 1..85 is -30..+50 dB; -50..-31 dB fold to 86..105.
    let irpt = if isnr <= -31 { isnr + 101 } else { isnr };
    irpt + 35
}

fn snr_from_report_index(irpt: i32) -> i32 {
    let isnr = irpt - 35;
    if isnr > 50 { isnr - 101 } else { isnr }
}

/// write(crpt,'(i3.2)') isnr, a leading blank made '+'.
fn format_snr_report(isnr: i32) -> S {
    let mut c = fmt_i(isnr as i64, 3, 2);
    if c[0] == b' ' {
        c[0] = b'+';
    }
    c
}

fn rtty_report_index(r: &[u8]) -> i32 {
    if len_trim(r) != 3 || ch(r, 1) != b'5' || !(b'2'..=b'9').contains(&ch(r, 2)) || ch(r, 3) != b'9' {
        return -1;
    }
    (ch(r, 2) - b'2') as i32
}

fn format_rtty_report(irpt: i32) -> S {
    [b"5", &fmt_i(irpt as i64 + 2, 1, 1)[..], b"9"].concat()
}

fn format_vhf_exchange(irpt: i32, iserial: i32) -> S {
    [fmt_i(52 + irpt as i64, 2, 1), fmt_i(iserial as i64, 4, 4)].concat()
}

fn format_exchange_message(call_1: &[u8], call_2: &[u8], ir: i32, exchange: &[u8], separate_r: bool) -> S {
    let r: &[u8] = match (ir == 1, separate_r) {
        (false, _) => b" ",
        (true, true) => b" R ",
        (true, false) => b" R",
    };
    fix(&[trim(call_1), b" ", trim(call_2), r, exchange].concat(), 37)
}

fn format_type3_message(itu: i32, ir: i32, call_1: &[u8], call_2: &[u8], crpt: &[u8], exchange: &[u8]) -> S {
    let body = format_exchange_message(call_1, call_2, ir, &[crpt, b" ", exchange].concat(), true);
    if itu == 1 {
        fix(&[b"TU; ", trim(&body)].concat(), 37)
    } else {
        body
    }
}

fn type3_message_len(itu: i32, ir: i32, n1: i32, n2: i32, nexch: i32) -> i32 {
    let mut n = n1 + 1 + n2 + 1 + 3 + 1 + nexch;
    if ir == 1 {
        n = n1 + 1 + n2 + 3 + 3 + 1 + nexch;
    }
    if itu == 1 {
        n += 4;
    }
    n
}

fn type3_display_call_len(n28: i32, call: &[u8]) -> i32 {
    let n = len_trim(call) as i32;
    if (NTOKENS..NTOKENS + MAX22).contains(&n28) {
        return if n > 11 { -1 } else { n + 2 };
    }
    n
}

fn type3_display_fits(itu: i32, ir: i32, n28a: i32, n28b: i32, c1: &[u8], c2: &[u8], exch: &[u8]) -> bool {
    let n1 = type3_display_call_len(n28a, c1);
    let n2 = type3_display_call_len(n28b, c2);
    n1 >= 0 && n2 >= 0 && type3_message_len(itu, ir, n1, n2, len_trim(exch) as i32) <= 37
}

fn type3_render_fits(itu: i32, ir: i32, c1: &[u8], c2: &[u8], exch: &[u8]) -> bool {
    if ch(c1, 1) == b'<' && indexc(c1, b'>') < 1 || ch(c2, 1) == b'<' && indexc(c2, b'>') < 1 {
        return false;
    }
    type3_message_len(itu, ir, len_trim(c1) as i32, len_trim(c2) as i32, len_trim(exch) as i32) <= 37
}

fn format_qso_tail(call_1: &[u8], call_2: &[u8], itail: i32) -> S {
    let tail: &[u8] = match itail {
        1 => b" RRR",
        2 => b" RR73",
        3 => b" 73",
        _ => b"",
    };
    fix(&[trim(call_1), b" ", trim(call_2), tail].concat(), 37)
}

fn qso_tail_index(t: &[u8]) -> i32 {
    if feq(t, b"RRR") {
        1
    } else if feq(t, b"RR73") {
        2
    } else if feq(t, b"73") {
        3
    } else {
        0
    }
}

fn all_digits(t: &[u8]) -> bool {
    let n = len_trim(t);
    n >= 1 && t[..n].iter().all(|&c| is_digit(c))
}

/// read(token,*) value on digits only: fails past huge(0).
fn parse_uint(t: &[u8]) -> Option<i32> {
    if !all_digits(t) {
        return None;
    }
    let mut v: i64 = 0;
    for &c in trim(t) {
        v = 10 * v + (c - b'0') as i64;
        if v > i32::MAX as i64 {
            return None;
        }
    }
    Some(v as i32)
}

fn parse_signed_report(t: &[u8]) -> Option<i32> {
    if len_trim(t) != 3 || !matches!(ch(t, 1), b'+' | b'-') || !is_digit(ch(t, 2)) || !is_digit(ch(t, 3)) {
        return None;
    }
    let v = 10 * (ch(t, 2) - b'0') as i32 + (ch(t, 3) - b'0') as i32;
    Some(if ch(t, 1) == b'-' { -v } else { v })
}

fn parse_dxpedition_report(t: &[u8]) -> Option<i32> {
    let isnr = parse_signed_report(t)?;
    if !(-30..=32).contains(&isnr) {
        return None;
    }
    let n5 = (isnr + 30) / 2;
    (2 * n5 - 30 == isnr).then_some(n5)
}

fn parse_type3_serial(t: &[u8]) -> Option<i32> {
    if len_trim(t) != 4 {
        return None;
    }
    parse_uint(t).filter(|n| (1..=7999).contains(n))
}

fn parse_wspr_dbm(t: &[u8]) -> Option<i32> {
    let dbm = parse_uint(t)?;
    if len_trim(t) > 1 && ch(t, 1) == b'0' || !(0..=60).contains(&dbm) {
        return None;
    }
    let idbm = nint(0.3f32 * dbm as f32);
    (nint(idbm as f32 * 10.0 / 3.0) == dbm).then_some(idbm)
}

fn parse_field_day_exchange(t: &[u8]) -> Option<(i32, i32)> {
    let n = len_trim(t);
    if n < 2 || n > 2 && ch(t, 1) == b'0' {
        return None;
    }
    let ntx = parse_uint(sub(t, 1, n - 1))?;
    if !(1..=32).contains(&ntx) {
        return None;
    }
    let nclass = ch(t, n) as i32 - b'A' as i32;
    (0..=5).contains(&nclass).then_some((ntx, nclass))
}

fn valid_hash_call_token(t: &[u8]) -> bool {
    let n = len_trim(t);
    (5..=13).contains(&n)
        && ch(t, 1) == b'<'
        && ch(t, n) == b'>'
        && indexc(sub(t, 2, n - 1), b'<') == 0
        && indexc(sub(t, 2, n - 1), b'>') == 0
}

fn valid_cq_modifier(t: &[u8]) -> bool {
    let n = len_trim(t);
    if !(1..=4).contains(&n) {
        return false;
    }
    let (mut nletters, mut ndigits) = (0, 0);
    for &c in &t[..n] {
        if is_upper(c) {
            nletters += 1;
        } else if is_digit(c) {
            ndigits += 1;
        } else {
            return false;
        }
    }
    ndigits == 3 && nletters == 0 || (1..=4).contains(&nletters) && ndigits == 0
}

/// pack77_split_source_tokens: upper case, NUL as blank, words of at most `wlen` characters, at most `max_words`
/// of them; None past either.
fn split_source_tokens(msg: &[u8], max_words: usize, wlen: usize) -> Option<(usize, Vec<S>)> {
    let mut w = vec![blank(wlen); max_words];
    let (mut nwords, mut n, mut c0) = (0usize, 0usize, b' ');
    for i in 1..=len_trim(msg) {
        let mut c = ch(msg, i);
        if c == 0 {
            c = b' ';
        }
        c = c.to_ascii_uppercase();
        if c == b' ' && c0 == b' ' {
            continue;
        }
        if c != b' ' && c0 == b' ' {
            nwords += 1;
            n = 0;
            if nwords > max_words {
                return None;
            }
        }
        if c != b' ' {
            n += 1;
            if n > wlen {
                return None;
            }
            w[nwords - 1][n - 1] = c;
        }
        c0 = c;
    }
    Some((nwords, w))
}

/// pack77_gate_message_checks: (the decoded words are the input's, a `<...>` standing for a call the candidate
/// stages; the rendering with hashes resolved fits 37 characters).
fn gate_message_checks(input: &[u8], decoded: &[u8], staged: &[Call]) -> (bool, bool) {
    let (Some((ni, it)), Some((nd, dt))) = (split_source_tokens(input, 19, 37), split_source_tokens(decoded, 19, 37))
    else {
        return (false, false);
    };
    if ni != nd {
        return (false, false);
    }
    let (mut matches, mut fits, mut nrender) = (true, true, 0usize);
    for i in 0..ni {
        let (d, t) = (&dt[i], &it[i]);
        if i > 0 {
            nrender += 1;
        }
        let mut token_match = false;
        if feq(d, t) {
            token_match = true;
            nrender += len_trim(d);
        } else {
            let mut body = fix(&[b"<", trim(t), b">"].concat(), 37);
            if feq(d, &body) {
                token_match = true;
                nrender += len_trim(d);
            } else if feq(d, b"<...>") {
                set(&mut body, t);
                let nbody = len_trim(&body);
                if nbody >= 2 && ch(&body, 1) == b'<' && ch(&body, nbody) == b'>' {
                    let inner = if nbody > 2 {
                        sub(t, 2, nbody - 1).to_vec()
                    } else {
                        S::new()
                    };
                    set(&mut body, &inner);
                }
                token_match = staged.iter().any(|c| feq(c, &body));
                if len_trim(&body) > 11 {
                    fits = false;
                }
                nrender += len_trim(&body) + 2;
            } else {
                nrender += len_trim(d);
            }
        }
        if !token_match {
            matches = false;
            if feq(d, b"<...>") {
                fits = false;
            }
        }
        if nrender > 37 {
            fits = false;
        }
    }
    (matches, fits)
}

fn c28_standard_shape(t: &[u8]) -> bool {
    let n = len_trim(t);
    if !(3..=6).contains(&n) || !t[..n].iter().all(|&c| is_upper(c) || is_digit(c)) {
        return false;
    }
    let iarea = (2..=n).rev().find(|&i| is_digit(ch(t, i))).unwrap_or(0);
    if iarea != 2 && iarea != 3 {
        return false;
    }
    let npdig = t[..iarea - 1].iter().filter(|&&c| is_digit(c)).count();
    let nplet = t[..iarea - 1].iter().filter(|&&c| is_upper(c)).count();
    if nplet == 0 || npdig >= iarea - 1 {
        return false;
    }
    t[iarea..n].iter().all(|&c| is_upper(c)) && n - iarea <= 3
}

/// A standard call as type 1 takes it (Q prefixes are not calls).
fn type12_standard_call(t: &[u8]) -> bool {
    c28_standard_shape(t) && ch(t, 1) != b'Q'
}

#[derive(Clone, Copy, PartialEq)]
enum Suffix {
    None,
    R,
    P,
}

struct Type12Call {
    c28_token: S, // 13
    suffix: Suffix,
    is_hash: bool,
    is_cq: bool,
}

fn parse_type12_call(token: &[u8], allow_special: bool) -> Option<Type12Call> {
    let mut s = Type12Call {
        c28_token: blank(13),
        suffix: Suffix::None,
        is_hash: false,
        is_cq: false,
    };
    let n = len_trim(token);
    if !(1..=13).contains(&n) {
        return None;
    }
    if allow_special {
        if feq(token, b"CQ") {
            set(&mut s.c28_token, b"CQ");
            s.is_cq = true;
            return Some(s);
        }
        if feq(token, b"DE") || feq(token, b"QRZ") {
            set(&mut s.c28_token, trim(token));
            return Some(s);
        }
        if n >= 4 && sub(token, 1, 3) == b"CQ_" {
            if !valid_cq_modifier(&fix(sub(token, 4, n), 37)) {
                return None;
            }
            set(&mut s.c28_token, trim(token));
            s.is_cq = true;
            return Some(s);
        }
    }
    if ch(token, 1) == b'<' || indexc(sub(token, 1, n), b'>') > 0 {
        if !valid_hash_call_token(token) {
            return None;
        }
        set(&mut s.c28_token, trim(token));
        s.is_hash = true;
        return Some(s);
    }
    let slash = indexc(sub(token, 1, n), b'/');
    let base = if slash > 0 {
        if slash < 2 || slash != n - 1 || indexc(sub(token, slash + 1, n), b'/') > 0 {
            return None;
        }
        s.suffix = match sub(token, slash, n) {
            b"/R" => Suffix::R,
            b"/P" => Suffix::P,
            _ => return None,
        };
        fix(sub(token, 1, slash - 1), 37)
    } else {
        fix(sub(token, 1, n), 37)
    };
    if !type12_standard_call(&base) {
        return None;
    }
    set(&mut s.c28_token, trim(&base));
    Some(s)
}

fn is_grid4(g: &[u8]) -> bool {
    g.len() >= 4
        && len_trim(g) == 4
        && (b'A'..=b'R').contains(&g[0])
        && (b'A'..=b'R').contains(&g[1])
        && is_digit(g[2])
        && is_digit(g[3])
}

fn is_grid6(g: &[u8], allow_grid4: bool) -> bool {
    if g.len() < 4 {
        return false;
    }
    let n = len_trim(g);
    if n == 4 {
        return allow_grid4 && is_grid4(sub(g, 1, 4));
    }
    g.len() >= 6 && n == 6 && is_grid4(sub(g, 1, 4)) && (b'A'..=b'X').contains(&g[4]) && (b'A'..=b'X').contains(&g[5])
}

fn grid4_index(g: &[u8]) -> i32 {
    (g[0] - b'A') as i32 * 1800 + (g[1] - b'A') as i32 * 100 + (g[2] - b'0') as i32 * 10 + (g[3] - b'0') as i32
}

fn grid6_index(g: &[u8]) -> i32 {
    grid4_index(g) * 576 + (g[4] - b'A') as i32 * 24 + (g[5] - b'A') as i32
}

struct Type12Source {
    call_1: Type12Call,
    call_2: Type12Call,
    ir: i32,
    igrid4: i32,
    i3: u8,
}

fn parse_type12_source(msg: &[u8]) -> Option<Type12Source> {
    let (nwords, w) = split_source_tokens(msg, 5, 37)?;
    if nwords < 2 {
        return None;
    }
    let mut call_1_token = w[0].clone();
    let (mut call_2_index, mut tail_start) = (2, 3);
    if feq(&w[0], b"CQ") && nwords >= 3 && valid_cq_modifier(&w[1]) {
        call_1_token = fix(&[b"CQ_", trim(&w[1])].concat(), 37);
        call_2_index = 3;
        tail_start = 4;
    }
    let call_1 = parse_type12_call(&call_1_token, true)?;
    let call_2 = parse_type12_call(&w[call_2_index - 1], false)?;
    if call_1.is_cq && call_2.is_hash {
        return None;
    }
    if call_1.is_hash && (call_2.suffix != Suffix::None || indexc(&call_2.c28_token, b'/') > 0) {
        return None;
    }
    if call_2.is_hash && (call_1.suffix != Suffix::None || indexc(&call_1.c28_token, b'/') > 0) {
        return None;
    }
    if call_1.suffix == Suffix::R && call_2.suffix == Suffix::P
        || call_1.suffix == Suffix::P && call_2.suffix == Suffix::R
    {
        return None;
    }
    let i3 = if call_1.suffix == Suffix::P || call_2.suffix == Suffix::P {
        2
    } else {
        1
    };
    let mut s = Type12Source {
        call_1,
        call_2,
        ir: 0,
        igrid4: 0,
        i3,
    };
    let ntail = nwords as i32 - tail_start as i32 + 1;
    if !(0..=2).contains(&ntail) {
        return None;
    }
    if ntail == 0 {
        s.igrid4 = MAXGRID4 + 1;
        return Some(s);
    }
    if ntail == 2 {
        let g = &w[tail_start];
        if !feq(&w[tail_start - 1], b"R") || s.call_1.is_cq || len_trim(g) != 4 || !is_grid4(g) {
            return None;
        }
        s.ir = 1;
        s.igrid4 = grid4_index(g);
        return Some(s);
    }
    let tail = &w[tail_start - 1];
    if len_trim(tail) == 4 && is_grid4(tail) {
        s.igrid4 = grid4_index(tail);
        return Some(s);
    }
    if s.call_1.is_cq {
        return None;
    }
    if matches!(ch(tail, 1), b'+' | b'-') {
        let irpt = report_index_from_snr(parse_signed_report(tail)?);
        if irpt < 1 {
            return None;
        }
        s.igrid4 = MAXGRID4 + irpt;
        return Some(s);
    }
    if sub(tail, 1, 2) == b"R+" || sub(tail, 1, 2) == b"R-" {
        let irpt = report_index_from_snr(parse_signed_report(&tail[1..])?);
        if irpt < 1 {
            return None;
        }
        s.ir = 1;
        s.igrid4 = MAXGRID4 + irpt;
        return Some(s);
    }
    let itail = qso_tail_index(tail);
    if itail < 1 {
        return None;
    }
    s.igrid4 = MAXGRID4 + itail + 1;
    Some(s)
}

/// A call a 28-bit field can carry: special tokens aside, a standard call or one with a single '/' (hashed).
fn valid_c28_call_slot(t: &[u8]) -> bool {
    let n = len_trim(t);
    if !(3..=13).contains(&n) || valid_hash_call_token(t) {
        return false;
    }
    if !t[..n].iter().all(|&c| is_upper(c) || is_digit(c) || c == b'/') {
        return false;
    }
    if type12_standard_call(t) {
        return true;
    }
    let slash = indexc(sub(t, 1, n), b'/');
    slash >= 2 && slash < n && indexc(sub(t, slash + 1, n), b'/') == 0
}

struct DxpeditionSource {
    call_1: S, // 13
    call_2: S,
    hash_token: S,
    n5: i32,
}

fn parse_dxpedition_source(msg: &[u8]) -> Option<DxpeditionSource> {
    let (nwords, w) = split_source_tokens(msg, 5, 37)?;
    if nwords != 5
        || !feq(&w[1], b"RR73;")
        || !valid_c28_call_slot(&w[0])
        || !valid_c28_call_slot(&w[2])
        || !valid_hash_call_token(&w[3])
    {
        return None;
    }
    let n5 = parse_dxpedition_report(&w[4])?;
    Some(DxpeditionSource {
        call_1: fix(trim(&w[0]), 13),
        call_2: fix(trim(&w[2]), 13),
        hash_token: fix(trim(&w[3]), 13),
        n5,
    })
}

struct FieldDaySource {
    call_1: S,
    call_2: S,
    ir: i32,
    ntx: i32,
    nclass: i32,
    isec: i32,
}

fn parse_field_day_source(msg: &[u8]) -> Option<FieldDaySource> {
    let (nwords, w) = split_source_tokens(msg, 5, 37)?;
    if !(4..=5).contains(&nwords) {
        return None;
    }
    let sec = &w[nwords - 1];
    let isec = arrl_section_index(sec);
    if isec == -1 || len_trim(sec) != len_trim(&arrl_section_name(isec)) {
        return None;
    }
    if !valid_c28_call_slot(&w[0]) || !valid_c28_call_slot(&w[1]) {
        return None;
    }
    let mut ir = 0;
    if nwords == 5 {
        if !feq(&w[2], b"R") {
            return None;
        }
        ir = 1;
    }
    let (ntx, nclass) = parse_field_day_exchange(&w[nwords - 2])?;
    Some(FieldDaySource {
        call_1: fix(trim(&w[0]), 13),
        call_2: fix(trim(&w[1]), 13),
        ir,
        ntx,
        nclass,
        isec,
    })
}

fn wspr_affix_index(t: &[u8], slash: usize, len: usize) -> Option<i32> {
    if slash <= 4 && len - slash < 3 || slash > 4 && len - slash > 3 {
        return None;
    }
    if (1..slash).chain(slash + 1..=len).any(|i| indexc(BASE36, ch(t, i)) < 1) {
        return None;
    }
    let b36 = |i: usize| indexc(BASE36, ch(t, i)) as i32 - 1;
    let mut npfx = 0;
    if slash <= 4 {
        npfx = b36(1);
        if slash >= 3 {
            npfx = 36 * npfx + b36(2);
        }
        if slash == 4 {
            npfx = 36 * npfx + b36(3);
        }
    } else {
        match len - slash {
            1 => npfx = b36(slash + 1),
            2 => npfx = 36 * b36(slash + 1) + b36(slash + 2),
            3 => {
                if !is_digit(ch(t, slash + 3)) {
                    return None;
                }
                npfx = 360 * b36(slash + 1) + 10 * b36(slash + 2) + b36(slash + 3);
            }
            _ => {}
        }
        npfx += WSPR_NZZZ;
    }
    Some(npfx)
}

/// The prefix or suffix text of a WSPR type 2 npfx (3 characters) and whether it is a prefix.
fn wspr_affix_text(npfx: i32) -> Option<(S, bool)> {
    let mut c = blank(3);
    let mut n = npfx;
    let is_prefix = n < WSPR_NZZZ;
    if is_prefix {
        for i in (1..=3).rev() {
            c[i - 1] = BASE36[(n % 36) as usize];
            n /= 36;
            if n == 0 {
                break;
            }
        }
    } else {
        n -= WSPR_NZZZ;
        if n <= 35 {
            c[0] = BASE36[n as usize];
        } else if n <= 1295 {
            c[0] = BASE36[(n / 36) as usize];
            c[1] = BASE36[(n % 36) as usize];
        } else if n <= 12959 {
            c[0] = BASE36[(n / 360) as usize];
            c[1] = BASE36[((n / 10) % 36) as usize];
            c[2] = BASE36[(n % 10) as usize];
        } else {
            return None;
        }
    }
    Some((c, is_prefix))
}

enum WsprSource {
    /// CALL GRID4 DBM
    Type1 { call: S, grid4: S, idbm: i32 },
    /// PFX/CALL DBM or CALL/SFX DBM
    Type2 { base_call: S, npfx: i32, idbm: i32 },
    /// <CALL> GRID6: only with WSJT-X's prefer_wspr_50bit option (FST4W), never here.
    Type3,
}

fn parse_wspr_source(msg: &[u8]) -> Option<WsprSource> {
    let (nwords, w) = split_source_tokens(msg, 3, 37)?;
    if !(2..=3).contains(&nwords) {
        return None;
    }
    let (m1, m2) = (len_trim(&w[0]), len_trim(&w[1]));
    if nwords == 3 {
        if !type12_standard_call(&w[0]) || !(m2 == 4 && is_grid4(&w[1])) {
            return None;
        }
        let idbm = parse_wspr_dbm(&w[2])?;
        return Some(WsprSource::Type1 {
            call: fix(trim(&w[0]), 13),
            grid4: sub(&w[1], 1, 4).to_vec(),
            idbm,
        });
    }
    if (5..=10).contains(&m1) && m2 <= 2 {
        let slash = indexc(sub(&w[0], 1, m1), b'/');
        if slash >= 2 && slash < m1 && indexc(sub(&w[0], slash + 1, m1), b'/') == 0 {
            let base = if slash <= 4 {
                fix(sub(&w[0], slash + 1, m1), 37)
            } else {
                fix(sub(&w[0], 1, slash - 1), 37)
            };
            if type12_standard_call(&base) {
                let idbm = parse_wspr_dbm(&w[1])?;
                let npfx = wspr_affix_index(&w[0], slash, m1)?;
                let (cpfx, is_prefix) = wspr_affix_text(npfx)?;
                let cpfx = adjustl(&cpfx);
                if slash <= 4 {
                    if !is_prefix || !feq(trim(&cpfx), sub(&w[0], 1, slash - 1)) {
                        return None;
                    }
                } else if is_prefix || !feq(trim(&cpfx), sub(&w[0], slash + 1, m1)) {
                    return None;
                }
                return Some(WsprSource::Type2 {
                    base_call: fix(trim(&base), 6),
                    npfx,
                    idbm,
                });
            }
        }
    }
    if (5..=12).contains(&m1) && m2 <= 6 {
        if !valid_hash_call_token(&w[0]) || !is_grid6(&w[1], true) {
            return None;
        }
        return Some(WsprSource::Type3);
    }
    None
}

struct Type3Source {
    call_1: S,
    call_2: S,
    itu: i32,
    ir: i32,
    irpt: i32,
    nexch: i32,
}

fn parse_type3_source(msg: &[u8]) -> Option<Type3Source> {
    let (nwords, w) = split_source_tokens(msg, 6, 37)?;
    if !(4..=6).contains(&nwords) {
        return None;
    }
    let itu = feq(&w[0], b"TU;") as usize;
    let ir = feq(&w[2 + itu], b"R") as usize;
    let report_index = 3 + itu + ir;
    if !valid_c28_call_slot(&w[itu]) || !valid_c28_call_slot(&w[1 + itu]) {
        return None;
    }
    let exchange_index = report_index + 1;
    if exchange_index != nwords {
        return None;
    }
    let irpt = rtty_report_index(&w[report_index - 1]);
    if irpt < 0 {
        return None;
    }
    let x = &w[exchange_index - 1];
    let nexch = if let Some(nserial) = parse_type3_serial(x) {
        nserial
    } else {
        let imult = rtty_multiplier_index(x);
        if imult <= 0 || len_trim(x) != len_trim(&rtty_multiplier_name(imult)) {
            return None;
        }
        8000 + imult
    };
    Some(Type3Source {
        call_1: fix(trim(&w[itu]), 13),
        call_2: fix(trim(&w[1 + itu]), 13),
        itu: itu as i32,
        ir: ir as i32,
        irpt,
        nexch,
    })
}

fn valid_type4_c11(t: &[u8]) -> bool {
    let n = len_trim(t);
    (1..=11).contains(&n) && t[..n].iter().all(|&c| indexc(BASE38, c) >= 1)
}

struct Type4Source {
    hash_token: S, // 13
    c11: S,        // 11
    icq: i32,
    iflip: i32,
    itail: i32,
}

fn parse_type4_source(msg: &[u8]) -> Option<Type4Source> {
    let (nwords, w) = split_source_tokens(msg, 3, 37)?;
    if !(2..=3).contains(&nwords) {
        return None;
    }
    let hash_1 = valid_hash_call_token(&w[0]);
    let hash_2 = valid_hash_call_token(&w[1]);
    let mut s = Type4Source {
        hash_token: blank(13),
        c11: blank(11),
        icq: 0,
        iflip: 0,
        itail: 0,
    };
    if feq(&w[0], b"CQ") {
        let c = &w[1];
        if nwords != 2 || hash_2 || len_trim(c) < 5 || !valid_type4_c11(c) || type12_standard_call(c) {
            return None;
        }
        set(&mut s.c11, sub(c, 1, 11));
        s.icq = 1;
        return Some(s);
    }
    if nwords == 3 {
        s.itail = qso_tail_index(&w[2]);
        if s.itail == 0 {
            return None;
        }
    }
    let (hash, call, iflip) = match (hash_1, hash_2) {
        (true, false) => (&w[0], &w[1], 0),
        (false, true) => (&w[1], &w[0], 1),
        _ => return None,
    };
    if !valid_type4_c11(call) || type12_standard_call(call) {
        return None;
    }
    set(&mut s.hash_token, trim(hash));
    set(&mut s.c11, sub(call, 1, 11));
    s.iflip = iflip;
    Some(s)
}

struct Type5Source {
    hash_token_1: S,
    hash_token_2: S,
    grid6: S,
    ir: i32,
    irpt: i32,
    iserial: i32,
}

fn parse_type5_source(msg: &[u8]) -> Option<Type5Source> {
    let (nwords, w) = split_source_tokens(msg, 5, 37)?;
    if !(4..=5).contains(&nwords) || !valid_hash_call_token(&w[0]) || !valid_hash_call_token(&w[1]) {
        return None;
    }
    let mut ir = 0;
    if nwords == 5 {
        if !feq(&w[2], b"R") {
            return None;
        }
        ir = 1;
    }
    let x = &w[nwords - 2];
    if len_trim(x) != 6 {
        return None;
    }
    let nx = parse_uint(x)?;
    if !(520001..=592047).contains(&nx) {
        return None;
    }
    let iserial = nx % 10000;
    if !(1..=2047).contains(&iserial) {
        return None;
    }
    let g = &w[nwords - 1];
    if len_trim(g) != 6 || !is_grid6(g, false) {
        return None;
    }
    Some(Type5Source {
        hash_token_1: fix(trim(&w[0]), 13),
        hash_token_2: fix(trim(&w[1]), 13),
        grid6: sub(g, 1, 6).to_vec(),
        ir,
        irpt: nx / 10000 - 52,
        iserial,
    })
}

fn type4_call_text_from_n58(n58: i64) -> S {
    let mut c = blank(11);
    let mut n = n58;
    for i in (0..11).rev() {
        c[i] = BASE38[(n % 38) as usize];
        n /= 38;
    }
    c
}

fn type4_n58_from_call_text(c11: &[u8]) -> i64 {
    c11[..11]
        .iter()
        .fold(0i64, |n, &c| n * 38 + indexc(BASE38, c) as i64 - 1)
}

fn to_grid4(n: i32) -> Option<S> {
    let j1 = n / 1800;
    let n = n - j1 * 1800;
    let j2 = n / 100;
    let n = n - j2 * 100;
    let j3 = n / 10;
    let j4 = n - j3 * 10;
    if !(0..=17).contains(&j1) || !(0..=17).contains(&j2) || !(0..=9).contains(&j3) || !(0..=9).contains(&j4) {
        return None;
    }
    Some(vec![b'A' + j1 as u8, b'A' + j2 as u8, b'0' + j3 as u8, b'0' + j4 as u8])
}

/// A 6-character locator from its index; `base` 24 (type 5) or 25 (WSPR type 3, where 24,24 is a 4-character one).
fn to_grid6(n: i32, base: i32) -> Option<S> {
    let b2 = base * base;
    let j1 = n / (1800 * b2);
    let n = n - j1 * 1800 * b2;
    let j2 = n / (100 * b2);
    let n = n - j2 * 100 * b2;
    let j3 = n / (10 * b2);
    let n = n - j3 * 10 * b2;
    let j4 = n / b2;
    let n = n - j4 * b2;
    let j5 = n / base;
    let j6 = n - j5 * base;
    let ok = |j: i32, hi: i32| (0..=hi).contains(&j);
    if !ok(j1, 17) || !ok(j2, 17) || !ok(j3, 9) || !ok(j4, 9) || !ok(j5, base - 1) || !ok(j6, base - 1) {
        return None;
    }
    let mut g = vec![
        b'A' + j1 as u8,
        b'A' + j2 as u8,
        b'0' + j3 as u8,
        b'0' + j4 as u8,
        b' ',
        b' ',
    ];
    if base == 24 || j5 != 24 || j6 != 24 {
        g[4] = b'A' + j5 as u8;
        g[5] = b'A' + j6 as u8;
    }
    Some(g)
}

// ---------------------------------------------------------------- schema (packjt77_schema.f90)

/// character*77 of '0' and '1'.
type C77 = S;

fn begin_message() -> C77 {
    vec![b'0'; 77]
}

fn field(c: &[u8], start: usize, width: usize) -> i64 {
    c[start - 1..start - 1 + width]
        .iter()
        .fold(0, |v, &b| 2 * v + (b == b'1') as i64)
}

/// The encode side's range check and bits (put_int): every field of a layout or none.
struct Writer {
    c: C77,
    ok: bool,
}

impl Writer {
    fn new() -> Writer {
        Writer {
            c: begin_message(),
            ok: true,
        }
    }
    fn put(&mut self, start: usize, width: usize, vmin: i64, vmax: i64, value: i64) -> &mut Writer {
        if self.ok {
            self.ok = (vmin..=vmax).contains(&value);
            if self.ok {
                for i in 0..width {
                    self.c[start - 1 + i] = if (value >> (width - 1 - i)) & 1 == 1 {
                        b'1'
                    } else {
                        b'0'
                    };
                }
            }
        }
        self
    }
    fn done(&mut self) -> Option<C77> {
        self.ok.then(|| std::mem::take(&mut self.c))
    }
}

fn encode_telemetry(t: [i64; 3]) -> Option<C77> {
    Writer::new()
        .put(1, 23, 0, 8388607, t[0])
        .put(24, 24, 0, 16777215, t[1])
        .put(48, 24, 0, 16777215, t[2])
        .put(72, 3, 5, 5, 5)
        .put(75, 3, 0, 0, 0)
        .done()
}

fn encode_dxpedition(n28a: i32, n28b: i32, n10: i32, n5: i32) -> Option<C77> {
    Writer::new()
        .put(1, 28, 0, M28, n28a as i64)
        .put(29, 28, 0, M28, n28b as i64)
        .put(57, 10, 0, 1023, n10 as i64)
        .put(67, 5, 0, 31, n5 as i64)
        .put(72, 3, 1, 1, 1)
        .put(75, 3, 0, 0, 0)
        .done()
}

#[allow(clippy::too_many_arguments)]
fn encode_field_day(n3: i64, n28a: i32, n28b: i32, ir: i32, intx: i32, nclass: i32, isec: i32) -> Option<C77> {
    Writer::new()
        .put(1, 28, 0, M28, n28a as i64)
        .put(29, 28, 0, M28, n28b as i64)
        .put(57, 1, 0, 1, ir as i64)
        .put(58, 4, 0, 15, intx as i64)
        .put(62, 3, 0, 7, nclass as i64)
        .put(65, 7, 0, 127, isec as i64)
        .put(72, 3, n3, n3, n3)
        .put(75, 3, 0, 0, 0)
        .done()
}

fn encode_wspr_type1(n28: i32, igrid4: i32, idbm: i32) -> Option<C77> {
    Writer::new()
        .put(1, 28, 0, M28, n28 as i64)
        .put(29, 15, 0, 32767, igrid4 as i64)
        .put(44, 5, 0, 18, idbm as i64)
        .put(49, 1, 0, 0, 0)
        .put(50, 1, 0, 0, 0)
        .put(51, 21, 0, 0, 0)
        .put(72, 3, 6, 6, 6)
        .put(75, 3, 0, 0, 0)
        .done()
}

fn encode_wspr_type2(n28: i32, npfx: i32, idbm: i32) -> Option<C77> {
    Writer::new()
        .put(1, 28, 0, M28, n28 as i64)
        .put(29, 16, 0, 65535, npfx as i64)
        .put(45, 5, 0, 18, idbm as i64)
        .put(50, 1, 1, 1, 1)
        .put(51, 21, 0, 0, 0)
        .put(72, 3, 6, 6, 6)
        .put(75, 3, 0, 0, 0)
        .done()
}

#[allow(clippy::too_many_arguments)]
fn encode_type12(i3: u8, n28a: i32, ipa: i32, n28b: i32, ipb: i32, ir: i32, igrid4: i32) -> Option<C77> {
    let i3 = i3 as i64;
    Writer::new()
        .put(1, 28, 0, M28, n28a as i64)
        .put(29, 1, 0, 1, ipa as i64)
        .put(30, 28, 0, M28, n28b as i64)
        .put(58, 1, 0, 1, ipb as i64)
        .put(59, 1, 0, 1, ir as i64)
        .put(60, 15, 0, 32767, igrid4 as i64)
        .put(75, 3, i3, i3, i3)
        .done()
}

fn encode_type3(itu: i32, n28a: i32, n28b: i32, ir: i32, irpt: i32, nexch: i32) -> Option<C77> {
    Writer::new()
        .put(1, 1, 0, 1, itu as i64)
        .put(2, 28, 0, M28, n28a as i64)
        .put(30, 28, 0, M28, n28b as i64)
        .put(58, 1, 0, 1, ir as i64)
        .put(59, 3, 0, 7, irpt as i64)
        .put(62, 13, 0, 8191, nexch as i64)
        .put(75, 3, 3, 3, 3)
        .done()
}

fn encode_type4(n12: i32, n58: i64, iflip: i32, nrpt: i32, icq: i32) -> Option<C77> {
    Writer::new()
        .put(1, 12, 0, 4095, n12 as i64)
        .put(13, 58, 0, (1 << 58) - 1, n58)
        .put(71, 1, 0, 1, iflip as i64)
        .put(72, 2, 0, 3, nrpt as i64)
        .put(74, 1, 0, 1, icq as i64)
        .put(75, 3, 4, 4, 4)
        .done()
}

fn encode_type5(n12: i32, n22: i32, ir: i32, irpt: i32, iserial: i32, igrid6: i32) -> Option<C77> {
    Writer::new()
        .put(1, 12, 0, 4095, n12 as i64)
        .put(13, 22, 0, 4194303, n22 as i64)
        .put(35, 1, 0, 1, ir as i64)
        .put(36, 3, 0, 7, irpt as i64)
        .put(39, 11, 1, 2047, iserial as i64)
        .put(50, 25, 0, 18662399, igrid6 as i64)
        .put(75, 3, 5, 5, 5)
        .done()
}

// ---------------------------------------------------------------- free text

/// 13 characters of ' 0-9A-Z+-./?' as a 71-bit base-42 number, right justified.
fn packtext77(c13: &[u8]) -> S {
    let w = adjustr(c13);
    let mut v: u128 = 0;
    for &c in &w[..13] {
        v = 42 * v + (indexc(TEXT_ALPHABET, c) as u128).saturating_sub(1);
    }
    (0..71)
        .map(|i| if (v >> (70 - i)) & 1 == 1 { b'1' } else { b'0' })
        .collect()
}

fn unpacktext77(c71: &[u8]) -> S {
    let mut v = c71[..71].iter().fold(0u128, |v, &b| 2 * v + (b == b'1') as u128);
    let mut c = blank(13);
    for i in (0..13).rev() {
        c[i] = TEXT_ALPHABET[(v % 42) as usize];
        v /= 42;
    }
    c
}

/// NUL to blank, upper case, blanks collapsed (leading ones dropped).
fn normalized_message(msg: &[u8]) -> S {
    let mut out = blank(37);
    let (mut c0, mut j) = (b' ', 0);
    for i in 1..=len_trim(msg).min(37) {
        let mut c = ch(msg, i);
        if c == 0 {
            c = b' ';
        }
        if c == b' ' && c0 == b' ' {
            continue;
        }
        c = c.to_ascii_uppercase();
        out[j] = c;
        j += 1;
        c0 = c;
    }
    out
}

fn free_text_alphabet_ok(msg: &[u8]) -> bool {
    trim(msg).iter().all(|&c| indexc(TEXT_ALPHABET, c) != 0)
}

fn free_text(msg: &[u8]) -> C77 {
    let mut m = fix(msg, 37);
    put(&mut m, 14, 37, b"");
    let mut c = begin_message();
    c[..71].copy_from_slice(&packtext77(sub(&m, 1, 13)));
    c
}

/// Free text exactly as typed (normalised), if it fits 13 characters of the alphabet.
fn free_text_exact(msg: &[u8]) -> Option<C77> {
    let m = normalized_message(msg);
    (len_trim(&m) <= 13 && free_text_alphabet_ok(&m)).then(|| free_text(&m))
}

/// Telemetry: up to 18 hex digits.
fn pack77_05(msg: &[u8]) -> Option<C77> {
    let mut text = adjustl(msg);
    let n = len_trim(&text);
    if !(1..=18).contains(&n) {
        return None;
    }
    for c in &mut text[..n] {
        *c = c.to_ascii_uppercase();
        if !c.is_ascii_hexdigit() {
            return None;
        }
    }
    let c18 = adjustr(&fix(&text[..n], 18));
    // read(c18,'(3z6)'): blanks in a field ignored.
    let mut t = [0i64; 3];
    for (k, v) in t.iter_mut().enumerate() {
        for &c in c18[6 * k..6 * k + 6].iter().filter(|&&c| c != b' ') {
            *v = 16 * *v + (c as char).to_digit(16).unwrap() as i64;
        }
    }
    encode_telemetry(t)
}

// ---------------------------------------------------------------- hashes

/// ihashcall: the top m bits of the low 64 bits of 47055833459*n8, n8 the call's first 11 characters in base 38
/// (a character outside it counting -1), in WSJT-X's 16-bit limbs with truncating division.
fn ihashcall(c: &[u8], m: u32) -> i32 {
    let mut n8: i64 = 0;
    for &ch in &c[..11] {
        n8 = 38 * n8 + indexc(BASE38, ch) as i64 - 1;
    }
    const HF: [i64; 4] = [2419, 62655, 10, 0];
    let mut b = [0i64; 4];
    let mut x = n8;
    for v in &mut b {
        *v = x % 65536;
        x /= 65536;
    }
    let mut p = [0i64; 4];
    let mut carry = 0;
    for i in 0..4 {
        let mut term = carry;
        for j in 0..=i {
            term += HF[j] * b[i - j];
        }
        p[i] = term % 65536;
        carry = term / 65536;
    }
    if m <= 16 {
        (p[3] / (1 << (16 - m))) as i32
    } else {
        (p[3] * (1 << (m - 16)) + p[2] / (1 << (32 - m))) as i32
    }
}

/// The call a "<CALL>" token or a plain call names (13 characters), if any.
fn normalize_hash_call(c13: &[u8]) -> Option<S> {
    let mut cw = fix(c13, 13);
    if cw[0] == b' ' || sub(&cw, 1, 5) == b"<...>" {
        return None;
    }
    if cw[0] == b'<' {
        if !valid_hash_call_token(&cw) {
            return None;
        }
        cw = fix(&cw[1..], 13);
        let i = indexc(&cw, b'>');
        if i > 0 {
            put(&mut cw, i, 13, b"");
        }
    }
    (len_trim(&cw) >= 3).then_some(cw)
}

/// The calls a candidate makes resolvable, saved to the tables if it is taken.
#[derive(Clone, Default)]
struct HashFacts(Vec<Call>);

impl HashFacts {
    fn stage(&mut self, c13: &[u8]) {
        if let Some(cw) = normalize_hash_call(c13)
            && self.0.len() < 32
        {
            self.0.push(to13(&cw));
        }
    }
    /// pack77_hash_index: a hash of the call a token names, staging it.
    fn hash_index(&mut self, token: &[u8], nbits: u32) -> Option<i32> {
        let cw = normalize_hash_call(token)?;
        let n = ihashcall(&cw, nbits);
        self.stage(&cw);
        Some(n)
    }
}

/// packjt77's pack28 for one call or token, with nothing remembered: the c28 a standard call packs to (other calls
/// give their 22-bit hash). For JTTY's call atoms, which take only standard calls that round-trip through
/// [`unpack28`].
pub fn pack28(call: &str) -> i32 {
    pack28_core(call.as_bytes(), &mut HashFacts::default())
}

/// packjt77's unpack28 with no calls known: whether `n28` is a call or token, and its text, trimmed (a hash comes
/// back as `<...>`).
pub fn unpack28(n28: i32) -> (bool, String) {
    let (ok, c13) = Packer::new().unpack28(n28);
    (ok, String::from_utf8_lossy(trim(&c13)).into_owned())
}

/// pack28_core: a special token, a 22-bit hash or a standard call as c28.
fn pack28_core(c13: &[u8], facts: &mut HashFacts) -> i32 {
    const A1: &[u8] = b" 0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    const A2: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    const A3: &[u8] = b"0123456789";
    const A4: &[u8] = b" ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let c13 = fix(c13, 13);
    let n28: i32 = 'n: {
        if sub(&c13, 1, 3) == b"DE " {
            break 'n 0;
        }
        if sub(&c13, 1, 4) == b"QRZ " {
            break 'n 1;
        }
        if sub(&c13, 1, 3) == b"CQ " {
            break 'n 2;
        }
        if sub(&c13, 1, 3) == b"CQ_" {
            let n = len_trim(&c13);
            if n >= 4 && valid_cq_modifier(sub(&c13, 4, n)) {
                if all_digits(sub(&c13, 4, n)) {
                    let nqsy = c13[3..6].iter().fold(0, |v, &c| 10 * v + (c - b'0') as i32);
                    break 'n 3 + nqsy;
                }
                let c4 = adjustr(&fix(sub(&c13, 4, n), 4));
                let m = c4
                    .iter()
                    .fold(0, |m, &c| 27 * m + if is_upper(c) { (c - b'A' + 1) as i32 } else { 0 });
                break 'n 3 + 1000 + m;
            }
        }
        if c13[0] == b'<' {
            if !valid_hash_call_token(&c13) {
                break 'n NTOKENS;
            }
            facts.stage(&c13);
            let i2 = indexc(&c13, b'>');
            break 'n NTOKENS + ihashcall(&fix(sub(&c13, 2, i2 - 1), 13), 22);
        }
        if !c28_standard_shape(&c13) {
            // A nonstandard call: its 22-bit hash.
            facts.stage(&c13);
            break 'n NTOKENS + ihashcall(&c13, 22);
        }
        let n = len_trim(&c13);
        let iarea = (2..=n).rev().find(|&i| is_digit(ch(&c13, i))).unwrap_or(1);
        facts.stage(&c13);
        let mut callsign = blank(6);
        if iarea == 2 {
            set(&mut callsign, &[b" ", sub(&c13, 1, 5)].concat());
        }
        if iarea == 3 {
            set(&mut callsign, sub(&c13, 1, 6));
        }
        let i = [
            indexc(A1, callsign[0]),
            indexc(A2, callsign[1]),
            indexc(A3, callsign[2]),
            indexc(A4, callsign[3]),
            indexc(A4, callsign[4]),
            indexc(A4, callsign[5]),
        ];
        if i.contains(&0) {
            break 'n NTOKENS + ihashcall(&c13, 22);
        }
        let i = i.map(|v| v as i32 - 1);
        36 * 10 * 27 * 27 * 27 * i[0]
            + 10 * 27 * 27 * 27 * i[1]
            + 27 * 27 * 27 * i[2]
            + 27 * 27 * i[3]
            + 27 * i[4]
            + i[5]
            + NTOKENS
            + MAX22
    };
    n28 & ((1 << 28) - 1)
}

/// lower_c28_slot: special tokens, explicit <CALL> hashes and standard calls; other calls hashed only where the
/// field allows it.
fn lower_c28_slot(token: &[u8], allow_auto_hash: bool, facts: &mut HashFacts) -> Option<i32> {
    let cw = fix(token, 13);
    if sub(&cw, 1, 3) == b"DE " || sub(&cw, 1, 4) == b"QRZ " || sub(&cw, 1, 3) == b"CQ " || sub(&cw, 1, 3) == b"CQ_" {
        let n28 = pack28_core(&cw, &mut facts.clone());
        if n28 < NTOKENS {
            return Some(n28);
        }
    }
    if valid_hash_call_token(&cw) || c28_standard_shape(&cw) || allow_auto_hash {
        return Some(pack28_core(&cw, facts));
    }
    None
}

fn c28_render_len(t: &[u8]) -> i32 {
    let m = len_trim(t) as i32;
    if valid_hash_call_token(t) || c28_standard_shape(t) {
        m
    } else if m > 11 {
        -1
    } else {
        m + 2
    }
}

/// genft4's own clean-up of the message before packing: everything from a NUL blank, and leading blanks stripped
/// as genft4.f90 strips them, `message = message(i+1:)` on its i-th pass, so that two or more leading blanks take
/// some of the message with them (in WSJT-X too).
fn genft4_message(msg: &[u8]) -> S {
    let mut m = fix(msg, 37);
    if let Some(k) = m.iter().position(|&c| c == 0) {
        m[k..].fill(b' ');
    }
    for i in 1..=37 {
        if m[0] != b' ' {
            break;
        }
        m = fix(&m[i..], 37);
    }
    m
}

// ---------------------------------------------------------------- the packer

/// A packed message: what WSJT-X's genft8 (or genft4) gives for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packed {
    /// The message type, 0..5.
    pub i3: u8,
    /// The subtype of type 0, 0..6 (0 for the other types).
    pub n3: u8,
    /// The 77 message bits, one per byte, most significant first.
    pub bits: [u8; 77],
    /// What the bits unpack to, as the other station will see it (trailing blanks trimmed): upper case, blanks
    /// collapsed, long free text cut to 13 characters, hashed calls `<...>` unless sent in full before.
    pub sent: String,
}

impl Packed {
    /// The message type's short name.
    pub fn kind(&self) -> &'static str {
        match (self.i3, self.n3) {
            (0, 0) => "free text",
            (0, 1) => "DXpedition",
            (0, 3) | (0, 4) => "Field Day",
            (0, 5) => "telemetry",
            (0, 6) => "WSPR",
            (1, _) => "standard",
            (2, _) => "/P",
            (3, _) => "RTTY contest",
            (4, _) => "nonstandard call",
            (5, _) => "EU VHF contest",
            _ => "unknown",
        }
    }
}

/// Why a message cannot be sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackError {
    /// No message type takes it, nor free text (a character outside `0-9 A-Z +-./?` in its first 13).
    Unencodable,
    /// It packs, as i3.n3, but would not unpack (a blank message).
    Unreadable { i3: u8, n3: u8 },
}

impl fmt::Display for PackError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            PackError::Unencodable => write!(f, "the message cannot be encoded"),
            PackError::Unreadable { i3, n3 } => write!(f, "the message packs as {i3}.{n3} but does not unpack"),
        }
    }
}

impl std::error::Error for PackError {}

/// A decode's outcome (unpack77_core).
struct Unpacked {
    ok: bool,
    i3: i32,
    n3: i32,
    msg: S, // 37
    /// Calls the decode would save to the hash tables, applied when it succeeds.
    hash_calls: Vec<Call>,
}

/// The WSJT-X packer and its hash tables: calls sent in full are remembered (by 10-, 12- and 22-bit hash) so a
/// later message's `<...>` names them, as one WSJT-X session does. One per transmitter; a fresh one knows no calls.
///
/// No "my call" is set: the tables hold only what was sent, so `<...>` stands for any call not sent before.
#[derive(Clone)]
pub struct Packer {
    calls10: Vec<Call>,
    calls12: Vec<Call>,
    calls22: Vec<Call>,
    ihash22: Vec<i32>,
    nzhash: usize,
}

impl Default for Packer {
    fn default() -> Packer {
        Packer::new()
    }
}

impl Packer {
    pub fn new() -> Packer {
        Packer {
            calls10: vec![[b' '; 13]; 1024],
            calls12: vec![[b' '; 13]; 4096],
            calls22: vec![[b' '; 13]; MAXHASH],
            ihash22: vec![-1; MAXHASH],
            nzhash: 0,
        }
    }

    /// Pack a message for FT8 (genft8): at most 37 characters are read; the hash tables learn its calls.
    pub fn pack(&mut self, msg: &str) -> Result<Packed, PackError> {
        self.genft8(&fix(&msg.as_bytes()[..msg.len().min(37)], 37))
    }

    /// Pack a message for FT4 (genft4): as [`Packer::pack`] but for genft4's handling of NULs and leading blanks.
    /// The bits are the message's, before FT4's scrambling ([`crate::ft4_tones`] applies it).
    pub fn pack_ft4(&mut self, msg: &str) -> Result<Packed, PackError> {
        self.genft8(&genft4_message(&msg.as_bytes()[..msg.len().min(37)]))
    }

    /// Pack for a mode.
    pub fn pack_for(&mut self, mode: crate::Mode, msg: &str) -> Result<Packed, PackError> {
        match mode {
            crate::Mode::Ft8 => self.pack(msg),
            crate::Mode::Ft4 => self.pack_ft4(msg),
        }
    }

    /// What [`Packer::pack_for`] would give now, without learning the message's calls: for previewing a message
    /// before it is sent.
    pub fn check(&self, mode: crate::Mode, msg: &str) -> Result<Packed, PackError> {
        self.clone().pack_for(mode, msg)
    }

    /// Forget every call.
    pub fn clear(&mut self) {
        *self = Packer::new();
    }

    fn genft8(&mut self, msg37: &[u8]) -> Result<Packed, PackError> {
        let Some((i3, n3, c77)) = self.pack77_legacy_truncating(msg37) else {
            return Err(PackError::Unencodable);
        };
        // unpack77(c77, 0) as genft8 calls it: unpack77's SAVEd hash of the (never set) my call is 0.
        let u = self.unpack77_core(&c77, 0);
        if !u.ok {
            return Err(PackError::Unreadable { i3, n3 });
        }
        for c in &u.hash_calls {
            self.save_hash_call(c);
        }
        let mut bits = [0u8; 77];
        for (b, &c) in bits.iter_mut().zip(&c77) {
            *b = (c == b'1') as u8;
        }
        Ok(Packed {
            i3,
            n3,
            bits,
            sent: String::from_utf8_lossy(trim(&u.msg)).into_owned(),
        })
    }

    // ------------------------------------------------------------ the tables

    fn save_hash_call(&mut self, c13: &[u8]) {
        let mut cw = fix(c13, 13);
        if cw[0] == b' ' || sub(&cw, 1, 5) == b"<...>" {
            return;
        }
        if cw[0] == b'<' {
            cw = fix(&cw[1..], 13);
        }
        let i = indexc(&cw, b'>');
        if i > 0 {
            put(&mut cw, i, 13, b"");
        }
        if len_trim(&cw) < 3 {
            return;
        }
        let c = to13(&cw);
        let n10 = ihashcall(&cw, 10);
        if (0..=1023).contains(&n10) {
            self.calls10[n10 as usize] = c;
        }
        let n12 = ihashcall(&cw, 12);
        if (0..=4095).contains(&n12) {
            self.calls12[n12 as usize] = c;
        }
        let n22 = ihashcall(&cw, 22);
        // A hash already there (over every entry, unused ones -1) takes the latest spelling in place; else a new
        // entry at the top, the table moved down.
        if self.ihash22.contains(&n22) {
            for k in 0..MAXHASH {
                if self.ihash22[k] == n22 {
                    self.calls22[k] = c;
                }
            }
            return;
        }
        self.ihash22.rotate_right(1);
        self.calls22.rotate_right(1);
        self.ihash22[0] = n22;
        self.calls22[0] = c;
        self.nzhash = (self.nzhash + 1).min(MAXHASH);
    }

    fn hash10(&self, n10: i32) -> S {
        match self.calls10.get(n10 as usize) {
            Some(c) if (0..=1023).contains(&n10) && len_trim(c) > 0 => fix(&[b"<", trim(c), b">"].concat(), 13),
            _ => fix(b"<...>", 13),
        }
    }

    fn hash12(&self, n12: i32) -> S {
        match self.calls12.get(n12 as usize) {
            Some(c) if (0..=4095).contains(&n12) && len_trim(c) > 0 => fix(&[b"<", trim(c), b">"].concat(), 13),
            _ => fix(b"<...>", 13),
        }
    }

    fn hash22(&self, n22: i32) -> S {
        match (0..self.nzhash).find(|&i| self.ihash22[i] == n22) {
            Some(i) => fix(&[b"<", trim(&self.calls22[i]), b">"].concat(), 13),
            None => fix(b"<...>", 13),
        }
    }

    // ------------------------------------------------------------ unpack77

    /// unpack28: a c28 as text (13 characters) and whether it is a call or token.
    fn unpack28(&self, n28_0: i32) -> (bool, S) {
        const C1: &[u8] = b" 0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
        const C2: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
        const C3: &[u8] = b"0123456789";
        const C4: &[u8] = b" ABCDEFGHIJKLMNOPQRSTUVWXYZ";
        let mut ok = true;
        let mut c13 = blank(13);
        let mut n28 = n28_0;
        let mut done = false;
        if n28 < NTOKENS {
            if n28 <= 2 {
                set(&mut c13, [&b"DE"[..], b"QRZ", b"CQ"][n28 as usize]);
                done = true;
            } else if n28 <= 1002 {
                set(&mut c13, &[b"CQ_", &fmt_i(n28 as i64 - 3, 3, 3)[..]].concat());
                done = true;
            } else if n28 <= 532443 {
                let mut n = n28 - 1003;
                let i1 = n / (27 * 27 * 27);
                n -= 27 * 27 * 27 * i1;
                let i2 = n / (27 * 27);
                n -= 27 * 27 * i2;
                let i3 = n / 27;
                let i4 = n - 27 * i3;
                let t = adjustl(&fix(
                    &[C4[i1 as usize], C4[i2 as usize], C4[i3 as usize], C4[i4 as usize]],
                    13,
                ));
                set(&mut c13, &[b"CQ_", sub(&t, 1, 10)].concat());
                done = true;
            }
        }
        if !done {
            n28 -= NTOKENS;
            if n28 < MAX22 {
                // A 22-bit hash (negative for the unused 532444..NTOKENS-1).
                c13 = self.hash22(n28);
            } else {
                let mut n = n28 - MAX22;
                let mut d = [0i32; 6];
                for (k, r) in [36 * 10 * 27 * 27 * 27, 10 * 27 * 27 * 27, 27 * 27 * 27, 27 * 27, 27, 1]
                    .iter()
                    .enumerate()
                {
                    d[k] = n / r;
                    n -= d[k] * r;
                }
                // (d[0] past the alphabet only for a c28 no call packs to: as the reference's read past it, NUL)
                let t = [
                    C1.get(d[0] as usize).copied().unwrap_or(0),
                    C2[d[1] as usize],
                    C3[d[2] as usize],
                    C4[d[3] as usize],
                    C4[d[4] as usize],
                    C4[d[5] as usize],
                ];
                c13 = adjustl(&fix(&t, 13));
                if !callok(trim(&c13)) {
                    c13 = fix(b"QU1RK", 13);
                    ok = false;
                }
            }
        }
        let i0 = indexc(&c13, b' ');
        if i0 != 0 && i0 < len_trim(&c13) {
            c13 = fix(b"QU1RK", 13);
            ok = false;
        }
        (ok, c13)
    }

    /// unpack77 with no calls set: `hashmy12` is the my-call hash type 5 compares with unguarded (genft8's unpack
    /// has unpack77's SAVEd 0, the packer's round trip -1).
    fn unpack77_core(&self, c77: &[u8], hashmy12: i32) -> Unpacked {
        let mut u = Unpacked {
            ok: false,
            i3: -1,
            n3: -1,
            msg: blank(37),
            hash_calls: Vec::new(),
        };
        if !c77.iter().all(|&c| c == b'0' || c == b'1') {
            set(&mut u.msg, b"failed unpack");
            return u;
        }
        u.i3 = field(c77, 75, 3) as i32;
        u.n3 = if u.i3 == 0 { field(c77, 72, 3) as i32 } else { 0 };
        u.ok = true;
        match u.i3 {
            0 => self.decode_i3_0(c77, &mut u),
            1 | 2 => self.decode_type12(c77, &mut u),
            3 => self.decode_type3(c77, &mut u),
            4 => self.decode_type4(c77, &mut u),
            5 => self.decode_type5(c77, hashmy12, &mut u),
            _ => u.ok = false,
        }
        // CQ addressed to a hashed call is no message in any type.
        if sub(&u.msg, 1, 4) == b"CQ <" {
            u.ok = false;
        }
        u
    }

    fn stage_unpack_hash_call(u: &mut Unpacked, c13: &[u8]) {
        if let Some(cw) = normalize_hash_call(c13)
            && u.hash_calls.len() < 32
        {
            u.hash_calls.push(to13(&cw));
        }
    }

    fn decode_i3_0(&self, c77: &[u8], u: &mut Unpacked) {
        let f = |s, w| field(c77, s, w) as i32;
        match u.n3 {
            0 => {
                // Free text.
                let mut m = blank(37);
                put(&mut m, 1, 13, &unpacktext77(&c77[..71]));
                u.msg = adjustl(&m);
                if u.msg[0] == b' ' {
                    u.ok = false;
                }
            }
            1 => {
                // K1ABC RR73; W9XYZ <KH1/KH7Z> -11: DXpedition.
                let (n28a, n28b, n10, n5) = (f(1, 28), f(29, 28), f(57, 10), f(67, 5));
                let crpt = format_snr_report(2 * n5 - 30);
                let (ok1, call_1) = self.unpack28(n28a);
                let (ok2, call_2) = self.unpack28(n28b);
                if !ok1 || n28a <= 2 || !ok2 || n28b <= 2 {
                    u.ok = false;
                }
                let call_3 = self.hash10(n10);
                u.msg = fix(
                    &[
                        trim(&call_1),
                        b" RR73; ",
                        trim(&call_2),
                        b" ",
                        trim(&call_3),
                        b" ",
                        &crpt,
                    ]
                    .concat(),
                    37,
                );
            }
            3 | 4 => {
                // WA9XYZ KA1ABC R 16A EMA: ARRL Field Day.
                let (n28a, n28b, ir, intx, nclass) = (f(1, 28), f(29, 28), f(57, 1), f(58, 4), f(62, 3));
                let mut isec = f(65, 7);
                if !(1..=NSEC as i32).contains(&isec) {
                    u.ok = false;
                    isec = 1;
                }
                let (ok1, call_1) = self.unpack28(n28a);
                let (ok2, call_2) = self.unpack28(n28b);
                if !ok1 || n28a <= 2 || !ok2 || n28b <= 2 {
                    u.ok = false;
                }
                let ntx = intx + 1 + if u.n3 == 4 { 16 } else { 0 };
                let mut cntx = fmt_i(ntx as i64, 2, 1);
                cntx.push(b'A' + nclass as u8);
                let exch = [trim(&adjustl(&cntx)), b" ", &arrl_section_name(isec)].concat();
                u.msg = format_exchange_message(&call_1, &call_2, ir, &exch, true);
            }
            5 => {
                // Telemetry: write(msg,'(3z6.6)').
                let t = format!("{:06X}{:06X}{:06X}", f(1, 23), f(24, 24), f(48, 24));
                u.msg = fix(t.as_bytes(), 37);
            }
            6 => self.decode_wspr(c77, u),
            _ => u.ok = false,
        }
    }

    fn decode_wspr(&self, c77: &[u8], u: &mut Unpacked) {
        let f = |s, w| field(c77, s, w) as i32;
        let payload = if c77[49] == b'1' {
            2
        } else if c77[48] == b'0' {
            1
        } else {
            3
        };
        match payload {
            2 => {
                let (n28, npfx, idbm) = (f(1, 28), f(29, 16), f(45, 5));
                if idbm > 18 || field(c77, 51, 21) != 0 {
                    u.ok = false;
                    return;
                }
                let dbm = nint(idbm as f32 * 10.0 / 3.0);
                let (ok, call_1) = self.unpack28(n28);
                if !ok {
                    u.ok = false;
                }
                let crpt = fmt_i(dbm as i64, 3, 1);
                let Some((cpfx, is_prefix)) = wspr_affix_text(npfx) else {
                    u.ok = false;
                    return;
                };
                let cpfx = adjustl(&cpfx);
                let call_1a = if is_prefix {
                    fix(&[trim(&cpfx), b"/", trim(&call_1)].concat(), 13)
                } else {
                    fix(&[trim(&call_1), b"/", trim(&cpfx)].concat(), 13)
                };
                u.msg = fix(&[trim(&call_1a), b" ", trim(&adjustl(&crpt))].concat(), 37);
                Self::stage_unpack_hash_call(u, &call_1a);
            }
            1 => {
                let (n28, igrid4, idbm) = (f(1, 28), f(29, 15), f(44, 5));
                if idbm > 18 || field(c77, 51, 21) != 0 {
                    u.ok = false;
                    return;
                }
                let dbm = nint(idbm as f32 * 10.0 / 3.0);
                let (ok, call_1) = self.unpack28(n28);
                if !ok {
                    u.ok = false;
                }
                let grid4 = to_grid4(igrid4).unwrap_or_else(|| {
                    u.ok = false;
                    blank(4)
                });
                let crpt = fmt_i(dbm as i64, 3, 1);
                u.msg = fix(&[trim(&call_1), b" ", &grid4, b" ", trim(&adjustl(&crpt))].concat(), 37);
                Self::stage_unpack_hash_call(u, &call_1);
            }
            _ => {
                // WSPR type 3 (selector 2), never packed here.
                let (n22, igrid6) = (f(1, 22), f(23, 25));
                if field(c77, 48, 3) != 2 || field(c77, 51, 21) != 0 {
                    u.ok = false;
                    return;
                }
                let (ok, call_1) = self.unpack28(n22 + NTOKENS);
                if !ok {
                    u.ok = false;
                }
                let grid6 = to_grid6(igrid6, 25).unwrap_or_else(|| {
                    u.ok = false;
                    blank(6)
                });
                u.msg = fix(&[trim(&call_1), b" ", &grid6].concat(), 37);
            }
        }
    }

    fn decode_type12(&self, c77: &[u8], u: &mut Unpacked) {
        let f = |s, w| field(c77, s, w) as i32;
        let (n28a, ipa, n28b, ipb, ir, igrid4) = (f(1, 28), f(29, 1), f(30, 28), f(58, 1), f(59, 1), f(60, 15));
        let (ok1, mut call_1) = self.unpack28(n28a);
        let (ok2, mut call_2) = self.unpack28(n28b);
        if !ok1 || !ok2 {
            u.ok = false;
        }
        if sub(&call_1, 1, 3) == b"CQ_" {
            call_1[2] = b' ';
        }
        let suffix: &[u8] = if u.i3 == 1 { b"/R" } else { b"/P" };
        if indexc(&call_1, b'<') == 0 {
            let i = indexc(&call_1, b' ');
            if i >= 4 && ipa == 1 {
                put(&mut call_1, i, i + 1, suffix);
            }
        }
        if indexc(&call_2, b'<') == 0 {
            let i = indexc(&call_2, b' ');
            if i >= 4 && ipb == 1 {
                put(&mut call_2, i, i + 1, suffix);
            }
            if i >= 4 {
                Self::stage_unpack_hash_call(u, &call_2);
            }
        }
        if igrid4 <= MAXGRID4 {
            let grid4 = to_grid4(igrid4).unwrap_or_else(|| {
                u.ok = false;
                blank(4)
            });
            u.msg = format_exchange_message(&call_1, &call_2, ir, &grid4, true);
            if sub(&u.msg, 1, 3) == b"CQ " && ir == 1 {
                u.ok = false;
            }
        } else {
            let irpt = igrid4 - MAXGRID4;
            if (1..=4).contains(&irpt) {
                u.msg = format_qso_tail(&call_1, &call_2, if irpt >= 2 { irpt - 1 } else { 0 });
            }
            if irpt >= 5 {
                let crpt = format_snr_report(snr_from_report_index(irpt));
                u.msg = format_exchange_message(&call_1, &call_2, ir, &crpt, false);
            }
            if sub(&u.msg, 1, 3) == b"CQ " && irpt >= 2 {
                u.ok = false;
            }
        }
    }

    fn decode_type3(&self, c77: &[u8], u: &mut Unpacked) {
        let f = |s, w| field(c77, s, w) as i32;
        let (itu, n28a, n28b, ir, irpt, nexch) = (f(1, 1), f(2, 28), f(30, 28), f(58, 1), f(59, 3), f(62, 13));
        let crpt = format_rtty_report(irpt);
        let (ok1, call_1) = self.unpack28(n28a);
        let (ok2, call_2) = self.unpack28(n28b);
        if !ok1 || !ok2 {
            u.ok = false;
        }
        let exchange = if nexch > 8000 && nexch - 8000 <= NUSCAN as i32 {
            fix(&rtty_multiplier_name(nexch - 8000), 4)
        } else if (1..=7999).contains(&nexch) {
            fmt_i(nexch as i64, 4, 4)
        } else {
            u.ok = false;
            return;
        };
        if !type3_render_fits(itu, ir, &call_1, &call_2, &exchange) {
            u.ok = false;
            return;
        }
        u.msg = format_type3_message(itu, ir, &call_1, &call_2, &crpt, &exchange);
    }

    fn decode_type4(&self, c77: &[u8], u: &mut Unpacked) {
        let n12 = field(c77, 1, 12) as i32;
        let c11 = type4_call_text_from_n58(field(c77, 13, 58));
        let (iflip, nrpt, icq) = (field(c77, 71, 1), field(c77, 72, 2) as i32, field(c77, 74, 1));
        let call_3 = self.hash12(n12);
        let (call_1, call_2) = if iflip == 0 {
            // The 12-bit hash is the call sent to.
            let call_2 = fix(&adjustl(&c11), 13);
            Self::stage_unpack_hash_call(u, &call_2);
            (call_3, call_2)
        } else {
            (fix(&adjustl(&c11), 13), call_3)
        };
        u.msg = if icq == 0 {
            format_qso_tail(&call_1, &call_2, if (1..=3).contains(&nrpt) { nrpt } else { 0 })
        } else {
            fix(&[b"CQ ", trim(&call_2)].concat(), 37)
        };
    }

    fn decode_type5(&self, c77: &[u8], hashmy12: i32, u: &mut Unpacked) {
        let f = |s, w| field(c77, s, w) as i32;
        let (n12, n22, ir, irpt, iserial, igrid6) = (f(1, 12), f(13, 22), f(35, 1), f(36, 3), f(39, 11), f(50, 25));
        if iserial < 1 || igrid6 > 18662399 {
            u.ok = false;
            return;
        }
        // Compared with no check that a call is set: before one is, unpack77's SAVEd hash is 0 and the call blank.
        let call_1 = if n12 == hashmy12 {
            fix(b"<>", 13)
        } else {
            self.hash12(n12)
        };
        let call_2 = self.hash22(n22);
        let cexch = format_vhf_exchange(irpt, iserial);
        let grid6 = to_grid6(igrid6, 24);
        u.ok = grid6.is_some();
        let grid6 = grid6.unwrap_or_else(|| blank(6));
        u.msg = format_exchange_message(&call_1, &call_2, ir, &[&cexch[..], b" ", &grid6].concat(), true);
    }

    // ------------------------------------------------------------ pack77

    /// take_candidate: an encoded candidate wins only if the decoder (no calls set, the tables as they are) gives
    /// back the words typed.
    fn take(&self, msg: &[u8], cand: Option<(u8, u8, C77, HashFacts)>) -> Option<(u8, u8, C77, HashFacts)> {
        let (i3, n3, c77, facts) = cand?;
        let d = self.unpack77_core(&c77, -1);
        let (matches, fits) = gate_message_checks(msg, &d.msg, &facts.0);
        (d.ok && d.i3 == i3 as i32 && d.n3 == n3 as i32 && matches && fits).then_some((i3, n3, c77, facts))
    }

    fn pack77_01(msg: &[u8]) -> Option<(u8, u8, C77, HashFacts)> {
        let s = parse_dxpedition_source(msg)?;
        let n1 = c28_render_len(&s.call_1);
        let n2 = c28_render_len(&s.call_2);
        if n1 < 0 || n2 < 0 || n1 + 1 + 5 + 1 + n2 + 1 + len_trim(&s.hash_token) as i32 + 1 + 3 > 37 {
            return None;
        }
        let mut facts = HashFacts::default();
        let n28a = lower_c28_slot(&s.call_1, true, &mut facts)?;
        let n28b = lower_c28_slot(&s.call_2, true, &mut facts)?;
        let n10 = facts.hash_index(&s.hash_token, 10)?;
        encode_dxpedition(n28a, n28b, n10, s.n5).map(|c| (0, 1, c, facts))
    }

    fn pack77_03(msg: &[u8]) -> Option<(u8, u8, C77, HashFacts)> {
        let s = parse_field_day_source(msg)?;
        let nexch = if s.ntx >= 10 { 3 } else { 2 };
        let n1 = c28_render_len(&s.call_1);
        let n2 = c28_render_len(&s.call_2);
        let sec = arrl_section_name(s.isec);
        let n = n1 + 1 + n2 + 1 + nexch + 1 + len_trim(&sec) as i32 + if s.ir == 1 { 2 } else { 0 };
        if n1 < 0 || n2 < 0 || n > 37 {
            return None;
        }
        let (n3, intx) = if s.ntx > 16 {
            (4, s.ntx - 17)
        } else {
            (3, s.ntx - 1)
        };
        let mut facts = HashFacts::default();
        let n28a = lower_c28_slot(&s.call_1, true, &mut facts)?;
        let n28b = lower_c28_slot(&s.call_2, true, &mut facts)?;
        encode_field_day(n3 as i64, n28a, n28b, s.ir, intx, s.nclass, s.isec).map(|c| (0, n3, c, facts))
    }

    fn pack77_06(msg: &[u8]) -> Option<(u8, u8, C77, HashFacts)> {
        let mut facts = HashFacts::default();
        let c = match parse_wspr_source(msg)? {
            WsprSource::Type1 { call, grid4, idbm } => {
                let n28 = lower_c28_slot(&call, false, &mut facts)?;
                encode_wspr_type1(n28, grid4_index(&grid4), idbm)
            }
            WsprSource::Type2 { base_call, npfx, idbm } => {
                let n28 = lower_c28_slot(&fix(&base_call, 13), false, &mut facts)?;
                encode_wspr_type2(n28, npfx, idbm)
            }
            WsprSource::Type3 => None,
        };
        c.map(|c| (0, 6, c, facts))
    }

    fn pack77_1(msg: &[u8]) -> Option<(u8, u8, C77, HashFacts)> {
        let s = parse_type12_source(msg)?;
        let mut facts = HashFacts::default();
        let n28a = lower_c28_slot(&s.call_1.c28_token, false, &mut facts)?;
        let n28b = lower_c28_slot(&s.call_2.c28_token, false, &mut facts)?;
        let ipa = (s.call_1.suffix != Suffix::None) as i32;
        let ipb = (s.call_2.suffix != Suffix::None) as i32;
        encode_type12(s.i3, n28a, ipa, n28b, ipb, s.ir, s.igrid4).map(|c| (s.i3, 0, c, facts))
    }

    fn pack77_3(msg: &[u8]) -> Option<(u8, u8, C77, HashFacts)> {
        let s = parse_type3_source(msg)?;
        let mut facts = HashFacts::default();
        let n28a = lower_c28_slot(&s.call_1, true, &mut facts)?;
        let n28b = lower_c28_slot(&s.call_2, true, &mut facts)?;
        let exchange = if s.nexch > 0 && s.nexch < 8000 {
            fmt_i(s.nexch as i64, 4, 4)
        } else if s.nexch > 8000 {
            fix(&rtty_multiplier_name(s.nexch - 8000), 4)
        } else {
            blank(4)
        };
        if !type3_display_fits(s.itu, s.ir, n28a, n28b, &s.call_1, &s.call_2, &exchange) {
            return None;
        }
        encode_type3(s.itu, n28a, n28b, s.ir, s.irpt, s.nexch).map(|c| (3, 0, c, facts))
    }

    fn pack77_4(msg: &[u8]) -> Option<(u8, u8, C77, HashFacts)> {
        let s = parse_type4_source(msg)?;
        let mut hash_token = s.hash_token.clone();
        if s.icq == 1 && len_trim(&hash_token) == 0 {
            set(&mut hash_token, &s.c11);
        }
        let mut facts = HashFacts::default();
        let n12 = facts.hash_index(&hash_token, 12)?;
        let n58 = type4_n58_from_call_text(&adjustr(&s.c11));
        let nrpt = if s.icq == 1 { 0 } else { s.itail };
        encode_type4(n12, n58, s.iflip, nrpt, s.icq).map(|c| (4, 0, c, facts))
    }

    fn pack77_5(msg: &[u8]) -> Option<(u8, u8, C77, HashFacts)> {
        let s = parse_type5_source(msg)?;
        let mut facts = HashFacts::default();
        let n12 = facts.hash_index(&s.hash_token_1, 12)?;
        let n22 = facts.hash_index(&s.hash_token_2, 22)?;
        encode_type5(n12, n22, s.ir, s.irpt, s.iserial, grid6_index(&s.grid6)).map(|c| (5, 0, c, facts))
    }

    /// pack77_encode_core (no options): the candidates in WSJT-X's order, then exact free text.
    fn pack77_encode_core(&self, msg0: &[u8]) -> Option<(u8, u8, C77, HashFacts)> {
        let msg = fix(msg0, 37);
        let word_overflow = split_source_tokens(&msg, 19, 13);
        let special = sub(&msg, 1, 3) == b"CQ " || sub(&msg, 1, 3) == b"DE " || sub(&msg, 1, 4) == b"QRZ ";
        let free = |m: &[u8]| free_text_exact(m).map(|c| (0, 0, c, HashFacts::default()));
        let tel = |m: &[u8]| pack77_05(m).map(|c| (0, 5, c, HashFacts::default()));
        let Some((nwords, _)) = word_overflow else {
            if !special && let Some(t) = tel(&msg) {
                return Some(t);
            }
            return free(&msg);
        };
        if !special {
            if let Some(r) = self.take(&msg, Self::pack77_01(&msg)) {
                return Some(r);
            }
            if let Some(r) = self.take(&msg, Self::pack77_03(&msg)) {
                return Some(r);
            }
            if nwords < 2
                && let Some(t) = tel(&msg)
            {
                return Some(t);
            }
        }
        for cand in [
            Self::pack77_06,
            Self::pack77_1,
            Self::pack77_3,
            Self::pack77_4,
            Self::pack77_5,
        ] {
            if let Some(r) = self.take(&msg, cand(&msg)) {
                return Some(r);
            }
        }
        free(&msg)
    }

    /// pack77_legacy_truncating_fallback: pack77 (its calls saved), else free text cut to 13 characters.
    fn pack77_legacy_truncating(&mut self, msg0: &[u8]) -> Option<(u8, u8, C77)> {
        if let Some((i3, n3, c77, facts)) = self.pack77_encode_core(msg0) {
            for c in &facts.0 {
                self.save_hash_call(c);
            }
            return Some((i3, n3, c77));
        }
        let msg = normalized_message(&fix(msg0, 37));
        if len_trim(&msg) < 1 {
            return None;
        }
        let payload = &msg[..13];
        free_text_alphabet_ok(payload).then(|| (0, 0, free_text(payload)))
    }
}

/// packjt77.f90's callok: a plausible standard call (as unpack28 checks one it decodes).
fn callok(w: &[u8]) -> bool {
    let islet = |c: u8| c.is_ascii_alphabetic();
    let n = len_trim(w);
    if n < 3 || ch(w, 1) == b'Q' {
        return false;
    }
    let i0 = (1..=n).rev().find(|&i| is_digit(ch(w, i))).unwrap_or(0);
    if i0 != 2 && i0 != 3 {
        return false;
    }
    let pfx = fix(sub(w, 1, i0 - 1), 2);
    let np = len_trim(&pfx);
    let ndp = pfx[..np].iter().filter(|&&c| is_digit(c)).count();
    let nlp = pfx[..np].iter().filter(|&&c| islet(c)).count();
    if nlp + ndp != np || nlp == 0 {
        return false;
    }
    let ns = n - i0;
    (1..=3).contains(&ns) && w[i0..n].iter().filter(|&&c| islet(c)).count() >= ns
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings() {
        assert_eq!(fmt_i(-8, 3, 2), b"-08");
        assert_eq!(fmt_i(7, 3, 2), b" 07");
        assert_eq!(fmt_i(1234, 3, 1), b"***");
        assert_eq!(format_snr_report(5), b"+05");
        assert_eq!(adjustr(b"AB  "), b"  AB");
        assert_eq!(genft4_message(b"  HELLO"), fix(b"ELLO", 37));
        assert_eq!(genft4_message(b"   HELLO"), fix(b"HELLO", 37));
    }

    #[test]
    fn free_text_round_trip() {
        let c = free_text(b"HELLO WORLD");
        assert_eq!(adjustl(&unpacktext77(&c[..71])), fix(b"HELLO WORLD", 13));
    }
}
