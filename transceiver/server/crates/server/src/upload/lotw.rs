//! LoTW without TQSL: the callsign certificate (.p12, saved from TQSL) read once and kept in the database, and
//! each upload a signed file made here, as TQSL makes one (its .tq8: the certificate, the station's location,
//! each QSO with its signature: RSA with SHA-1 over the fields LoTW checks), gzipped and sent to LoTW's upload
//! page, which says whether it took it.
//!
//! The station's location is the logbook's (its LoTW settings: DXCC entity, zones, state, county), else what the
//! QSOs say of it (MY_GRIDSQUARE, MY_IOTA, MY_CQ_ZONE ...); its fields as TQSL's configuration names them, those
//! a QSO's signature covers in TQSL's order.
//!
//! The cryptography is AWS-LC's (the library the TLS uses): PKCS#12 read with the password given (none, as TQSL
//! saves one by default), the key kept as DER, the signature PKCS#1 v1.5 with SHA-1.

use aws_lc_sys as ffi;
use base64::Engine as _;
use std::ffi::CString;
use std::io::Write as _;
use std::ptr::null_mut;
use x509_parser::prelude::*;

/// What a callsign certificate gives.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CertRead {
    pub callsign: String,
    pub name: String,
    pub dxcc: String,
    pub valid_from_ms: i64,
    pub valid_to_ms: i64,
    /// The QSO dates it signs (YYYY-MM-DD).
    pub qso_first: String,
    pub qso_end: String,
    pub cert_pem: String,
    pub key_der: Vec<u8>,
}

const OID_CALLSIGN: &[u64] = &[1, 3, 6, 1, 4, 1, 12348, 1, 1];
const OID_QSO_FIRST: &[u64] = &[1, 3, 6, 1, 4, 1, 12348, 1, 2];
const OID_QSO_END: &[u64] = &[1, 3, 6, 1, 4, 1, 12348, 1, 3];
const OID_DXCC: &[u64] = &[1, 3, 6, 1, 4, 1, 12348, 1, 4];

/// A file that's another of LoTW's, not a certificate: why it isn't (None: it may be one).
pub fn not_a_certificate(file_name: &str, bytes: &[u8]) -> Option<&'static str> {
    const WHY: &str = "that's a log file (a .tq8, .tq5 or ADIF), not the callsign certificate: in TQSL, Callsign Certificates, then Save the Callsign Certificate File (.p12)";
    let ext = file_name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    if ["tq8", "tq5", "adi", "adif"].contains(&ext.as_str()) || bytes.starts_with(&[0x1f, 0x8b]) {
        return Some(WHY);
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).to_ascii_lowercase();
    (head.contains("adif") || head.contains("<eor>")).then_some(WHY)
}

/// A .p12 read with its password ("" for none): the certificate, its key, and what LoTW's certificate says.
pub fn read_p12(bytes: &[u8], password: &str) -> Result<CertRead, String> {
    let pw = CString::new(password).map_err(|_| "the password can't have a NUL in it".to_string())?;
    let (cert_der, key_der) = unsafe {
        let mut p = bytes.as_ptr();
        let p12 = ffi::d2i_PKCS12(null_mut(), &mut p, bytes.len());
        if p12.is_null() {
            ffi::ERR_clear_error();
            return Err("that isn't a certificate file (.p12)".into());
        }
        let mut pkey: *mut ffi::EVP_PKEY = null_mut();
        let mut cert: *mut ffi::X509 = null_mut();
        let ok = ffi::PKCS12_parse(p12, pw.as_ptr(), &mut pkey, &mut cert, null_mut());
        ffi::PKCS12_free(p12);
        let free = |pkey: *mut ffi::EVP_PKEY, cert: *mut ffi::X509| {
            if !pkey.is_null() {
                ffi::EVP_PKEY_free(pkey);
            }
            if !cert.is_null() {
                ffi::X509_free(cert);
            }
        };
        if ok != 1 || pkey.is_null() || cert.is_null() {
            free(pkey, cert);
            ffi::ERR_clear_error();
            return Err(if password.is_empty() {
                "the certificate couldn't be read: it has a password (give it), or the file is damaged".into()
            } else {
                "the certificate couldn't be read: a wrong password, or the file is damaged".into()
            });
        }
        let n = ffi::i2d_X509(cert, null_mut());
        let k = ffi::i2d_PrivateKey(pkey, null_mut());
        if n <= 0 || k <= 0 {
            free(pkey, cert);
            ffi::ERR_clear_error();
            return Err("the certificate's key couldn't be read".into());
        }
        let mut cd = vec![0u8; n as usize];
        let mut kd = vec![0u8; k as usize];
        let mut q = cd.as_mut_ptr();
        ffi::i2d_X509(cert, &mut q);
        let mut q = kd.as_mut_ptr();
        ffi::i2d_PrivateKey(pkey, &mut q);
        free(pkey, cert);
        (cd, kd)
    };
    let (_, x) = X509Certificate::from_der(&cert_der).map_err(|e| format!("the certificate couldn't be read: {e}"))?;
    let oid = |o: &[u64]| x509_parser::oid_registry::Oid::from(o).expect("an OID");
    let callsign = x
        .subject()
        .iter_attributes()
        .find(|a| a.attr_type() == &oid(OID_CALLSIGN))
        .and_then(|a| a.as_str().ok())
        .unwrap_or("")
        .to_string();
    let name = x
        .subject()
        .iter_common_name()
        .next()
        .and_then(|a| a.as_str().ok())
        .unwrap_or("")
        .to_string();
    // (their values are the text itself, as TQSL reads them)
    let ext = |o: &[u64]| {
        x.extensions()
            .iter()
            .find(|e| e.oid == oid(o))
            .map(|e| String::from_utf8_lossy(e.value).trim().to_string())
            .unwrap_or_default()
    };
    let c = CertRead {
        callsign,
        name,
        dxcc: ext(OID_DXCC),
        valid_from_ms: x.validity().not_before.timestamp() * 1000,
        valid_to_ms: x.validity().not_after.timestamp() * 1000,
        qso_first: ext(OID_QSO_FIRST),
        qso_end: ext(OID_QSO_END),
        cert_pem: pem(&cert_der),
        key_der,
    };
    if c.callsign.is_empty() || c.dxcc.is_empty() {
        return Err("that isn't a LoTW callsign certificate (it has no callsign or DXCC entity)".into());
    }
    Ok(c)
}

/// A certificate as PEM (base64 in lines of 64).
pub fn pem(der: &[u8]) -> String {
    let b = base64::engine::general_purpose::STANDARD.encode(der);
    let mut s = String::from("-----BEGIN CERTIFICATE-----\n");
    for chunk in b.as_bytes().chunks(64) {
        s.push_str(std::str::from_utf8(chunk).unwrap_or(""));
        s.push('\n');
    }
    s.push_str("-----END CERTIFICATE-----\n");
    s
}

/// `text` signed with the key (DER): RSA PKCS#1 v1.5 over its SHA-1, in base64 with a line end, as LoTW takes it.
pub fn sign(key_der: &[u8], text: &str) -> Option<String> {
    let sig = unsafe {
        let mut p = key_der.as_ptr();
        let pkey = ffi::d2i_AutoPrivateKey(null_mut(), &mut p, key_der.len() as _);
        if pkey.is_null() {
            ffi::ERR_clear_error();
            return None;
        }
        let ctx = ffi::EVP_MD_CTX_new();
        let mut out = None;
        if !ctx.is_null() && ffi::EVP_DigestSignInit(ctx, null_mut(), ffi::EVP_sha1(), null_mut(), pkey) == 1 {
            let mut len = 0usize;
            if ffi::EVP_DigestSign(ctx, null_mut(), &mut len, text.as_ptr(), text.len()) == 1 {
                let mut buf = vec![0u8; len];
                if ffi::EVP_DigestSign(ctx, buf.as_mut_ptr(), &mut len, text.as_ptr(), text.len()) == 1 {
                    buf.truncate(len);
                    out = Some(buf);
                }
            }
        }
        if !ctx.is_null() {
            ffi::EVP_MD_CTX_free(ctx);
        }
        ffi::EVP_PKEY_free(pkey);
        if out.is_none() {
            ffi::ERR_clear_error();
        }
        out
    }?;
    Some(format!("{}\n", base64::engine::general_purpose::STANDARD.encode(sig)))
}

// ---------------------------------------------------------------------------------------------------------------
// The station's location

/// Where the QSOs were made from, as LoTW's station location has it (each "" when not given).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Station {
    /// Its DXCC entity (ADIF's number).
    pub dxcc: String,
    pub state: String,
    pub cnty: String,
    /// In Canada (its provinces then given).
    pub canada: bool,
    pub grid: String,
    pub iota: String,
    pub cq: String,
    pub itu: String,
}

const AU_STATES: &[&str] = &["ACT", "NSW", "VIC", "QLD", "SA", "WA", "TAS", "NT"];
const FI_KUNTA_5: &[&str] = &[
    "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16", "51",
];
const RU_MAP_15: &[(&str, &str)] = &[("EV", "EW"), ("YN", "JN"), ("KY", "KJ")];
const RU_MAP_54: &[(&str, &str)] = &[("CN", "CC"), ("YR", "JA")];
const RU_15: &[&str] = &[
    "AB", "AL", "AM", "BA", "BU", "CB", "CK", "CT", "EA", "EW", "GA", "HA", "HK", "HM", "IR", "JN", "KE", "KJ", "KK",
    "KN", "KT", "MG", "NS", "OB", "OM", "PK", "SL", "SV", "TM", "TN", "TO", "TU", "UO", "YA",
];
const RU_54: &[&str] = &[
    "AD", "AO", "AR", "BO", "BR", "CC", "CU", "DA", "IN", "IV", "JA", "KB", "KC", "KG", "KI", "KL", "KM", "KO", "KP",
    "KR", "KS", "KU", "LO", "LP", "MA", "MD", "MO", "MR", "MU", "NN", "NO", "NV", "OR", "PE", "PM", "PS", "RA", "RO",
    "SA", "SM", "SO", "SP", "SR", "ST", "TA", "TB", "TL", "TV", "UD", "UL", "VG", "VL", "VO", "VR",
];
const CN_PROVINCES: &[&str] = &[
    "AH", "BJ", "CQ", "FJ", "GD", "GS", "GX", "GZ", "HA", "HB", "HE", "HI", "HL", "HN", "JL", "JS", "JX", "LN", "NM",
    "NX", "QH", "SC", "SD", "SH", "SN", "SX", "TJ", "XJ", "XZ", "YN", "ZJ",
];

/// The region fields TQSL has for a certificate's entity, from the station's state: AU_STATE (Australia), FI_KUNTA
/// (Åland), RU_OBLAST (Russia), each "" when it isn't one TQSL knows.
pub fn region_fields(state: &str, cert_dxcc: &str) -> (String, String, String) {
    let state = state.trim();
    let (mut au, mut fi, mut ru) = (String::new(), String::new(), String::new());
    if state.is_empty() {
        return (au, fi, ru);
    }
    if cert_dxcc == "150" {
        let s = state.to_ascii_uppercase();
        if AU_STATES.contains(&s.as_str()) {
            au = s;
        }
    }
    if cert_dxcc == "5" {
        let k = state.trim_start_matches('0');
        let k = if k.is_empty() { "0" } else { k };
        if FI_KUNTA_5.contains(&k) {
            fi = k.to_string();
        }
    }
    if cert_dxcc == "15" || cert_dxcc == "54" {
        let mut code = state.to_ascii_uppercase();
        let (map, list) = if cert_dxcc == "15" {
            (RU_MAP_15, RU_15)
        } else {
            (RU_MAP_54, RU_54)
        };
        if let Some((_, to)) = map.iter().find(|(f, _)| *f == code) {
            code = to.to_string();
        }
        if list.contains(&code.as_str()) {
            ru = code;
        }
    }
    (au, fi, ru)
}

/// A Canadian province as LoTW has it (QC is PQ, NL NF).
pub fn ca_province(p: &str) -> String {
    match p {
        "QC" => "PQ".into(),
        "NL" => "NF".into(),
        _ => p.to_string(),
    }
}

/// A Chinese province, if it's one of TQSL's.
pub fn cn_province(p: &str) -> String {
    let p = p.trim().to_ascii_uppercase();
    if CN_PROVINCES.contains(&p.as_str()) {
        p
    } else {
        String::new()
    }
}

/// A Japanese prefecture (01 to 47), if it's one.
pub fn ja_prefecture(p: &str) -> String {
    let p = p.trim();
    let ok = p.len() == 2 && p.bytes().all(|b| b.is_ascii_digit()) && (1..=47).contains(&p.parse::<u32>().unwrap_or(0));
    if ok { p.to_string() } else { String::new() }
}

/// A satellite as LoTW names it, where that isn't as it's logged (ISS is ARISS ...).
pub fn lotw_satellite(name: &str) -> Option<&'static str> {
    const MAP: &[(&str, &str)] = &[
        ("ARISS", "ISS"),
        ("UKUBE1", "UKUBE-1"),
        ("KEDR", "ARISSAT-1"),
        ("TO-108", "CAS-6"),
        ("TAURUS", "TAURUS-1"),
        ("AISAT1", "AISAT-1"),
        ("UVSQ", "UVSQ-SAT"),
        ("CAS-3H", "LILACSAT-2"),
        ("IO-117", "GREENCUBE"),
        ("TEVEL1", "TEVEL-1"),
        ("TEVEL2", "TEVEL-2"),
        ("TEVEL3", "TEVEL-3"),
        ("TEVEL4", "TEVEL-4"),
        ("TEVEL5", "TEVEL-5"),
        ("TEVEL6", "TEVEL-6"),
        ("TEVEL7", "TEVEL-7"),
        ("TEVEL8", "TEVEL-8"),
        ("INSPR7", "INSPIRE-SAT 7"),
        ("SONATE", "SONATE-2"),
        ("AO-123", "ASRTU-1"),
        ("TEV2-1", "TEVEL2-1"),
        ("TEV2-2", "TEVEL2-2"),
        ("TEV2-3", "TEVEL2-3"),
        ("TEV2-4", "TEVEL2-4"),
        ("TEV2-5", "TEVEL2-5"),
        ("TEV2-6", "TEVEL2-6"),
        ("TEV2-7", "TEVEL2-7"),
        ("TEV2-8", "TEVEL2-8"),
        ("TEV2-9", "TEVEL2-9"),
        ("RS95S", "QMR-KWT-2"),
    ];
    let n = name.to_ascii_uppercase();
    MAP.iter().find(|(_, logged)| *logged == n).map(|(lotw, _)| *lotw)
}

// ---------------------------------------------------------------------------------------------------------------
// The signed file

/// A QSO as it's signed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Qso {
    pub id: i64,
    pub call: String,
    pub band: String,
    pub band_rx: String,
    /// YYYY-MM-DD and HH:MM:SS, UTC.
    pub date: String,
    pub time: String,
    pub mode: String,
    pub submode: String,
    /// Hz (None, or 0: not given).
    pub freq_hz: Option<u64>,
    pub freq_rx_hz: Option<u64>,
    pub sat: String,
    pub prop: String,
}

/// Hz as MHz, as LoTW's file gives a frequency: no trailing zeros, no point for a whole number.
pub fn mhz_text(hz: u64) -> String {
    let s = format!("{}.{:06}", hz / 1_000_000, hz % 1_000_000);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A field as TQSL writes one: <NAME:length>value.
fn field(name: &str, value: &str) -> String {
    format!("<{name}:{}>{value}", value.len())
}

/// A zone as the station's location gives it: its number, without a leading 0 (None: not given).
fn zone(z: &str) -> String {
    if z.is_empty() {
        String::new()
    } else {
        station::cabrillo::leading_int(z).to_string()
    }
}

/// The certificate and the station: what the file is signed for.
#[derive(Debug, Clone)]
pub struct Signer<'a> {
    pub callsign: &'a str,
    pub dxcc: &'a str,
    pub cert_pem: &'a str,
}

/// The signed file (before it's gzipped): the certificate, the station's location, each QSO signed by `sign`
/// (one it couldn't sign left out). With the ids of the QSOs in it.
pub fn tq8(c: &Signer, st: &Station, qsos: &[Qso], sign: &dyn Fn(&str) -> Option<String>) -> (String, Vec<i64>) {
    let (au, fi, ru) = region_fields(&st.state, c.dxcc);
    let grid = st.grid.to_ascii_uppercase();
    let iota = st.iota.to_ascii_uppercase();
    let cq = zone(&st.cq);
    let itu = zone(&st.itu);
    let ca = if !st.state.is_empty() && st.canada {
        ca_province(&st.state).to_ascii_uppercase()
    } else {
        String::new()
    };
    let cn = if c.dxcc == "318" {
        cn_province(&st.state)
    } else {
        String::new()
    };
    let ja = if c.dxcc == "339" {
        ja_prefecture(&st.state)
    } else {
        String::new()
    };
    let (mut us_state, mut us_county) = (String::new(), String::new());
    match st.dxcc.as_str() {
        "110" => {
            us_state = "HI".into();
            us_county = if st.cnty.trim().is_empty() {
                "Hawaii".into()
            } else {
                st.cnty.trim().into()
            };
        }
        "291" | "6" => {
            us_state = st.state.trim().into();
            us_county = st.cnty.trim().into();
        }
        _ => {}
    }
    let cert = c
        .cert_pem
        .trim()
        .replace("-----BEGIN CERTIFICATE-----", "")
        .replace("-----END CERTIFICATE-----", "");
    let cert = cert.trim();
    let opt = |name: &str, v: &str| {
        if v.is_empty() {
            "\n".to_string()
        } else {
            format!("{}\n", field(name, v))
        }
    };
    let mut out = String::new();
    out.push_str("<TQSL_IDENT:54>TQSL V2.5.4 Lib: V2.5 Config: V11.12 AllowDupes: false\n\n");
    out.push_str("<Rec_Type:5>tCERT\n<CERT_UID:1>1\n");
    out.push_str(&format!("<CERTIFICATE:{}>{cert}\n<EOR>\n\n", cert.len() + 1));
    out.push_str("<Rec_Type:8>tSTATION\n<STATION_UID:1>1\n<CERT_UID:1>1\n");
    out.push_str(&format!("{}\n", field("CALL", c.callsign)));
    out.push_str(&format!("{}\n", field("DXCC", c.dxcc)));
    for (name, v) in [
        ("AU_STATE", au.as_str()),
        ("CA_PROVINCE", ca.as_str()),
        ("CN_PROVINCE", cn.as_str()),
        ("CQZ", cq.as_str()),
        ("FI_KUNTA", fi.as_str()),
        ("GRIDSQUARE", grid.as_str()),
        ("IOTA", iota.as_str()),
        ("ITUZ", itu.as_str()),
        ("JA_PREFECTURE", ja.as_str()),
        ("RU_OBLAST", ru.as_str()),
        ("US_COUNTY", us_county.as_str()),
        ("US_STATE", us_state.as_str()),
    ] {
        out.push_str(&opt(name, v));
    }
    out.push_str("<EOR>\n\n");
    // (what every QSO's signature starts with: the station's fields, in TQSL's order)
    let mut station_sign = String::new();
    for v in [
        au.to_ascii_uppercase(),
        ca.clone(),
        cn.to_ascii_uppercase(),
        cq.clone(),
        fi.to_ascii_uppercase(),
        grid.clone(),
        iota.clone(),
        itu.clone(),
        ja.clone(),
        ru.to_ascii_uppercase(),
        us_county.to_ascii_uppercase(),
        us_state.to_ascii_uppercase(),
    ] {
        station_sign.push_str(&v);
    }
    let mut written = Vec::new();
    for q in qsos {
        let freq = q.freq_hz.filter(|&h| h > 0).map(mhz_text);
        let freq_rx = q.freq_rx_hz.filter(|&h| h > 0).map(mhz_text);
        let mode = station::confirm::lotw_mode(&q.mode.to_ascii_uppercase(), &q.submode.to_ascii_uppercase())
            .to_ascii_uppercase();
        let sat = if q.sat.is_empty() {
            String::new()
        } else {
            lotw_satellite(&q.sat).map_or_else(|| q.sat.clone(), str::to_string)
        };
        let time_z = format!("{}Z", q.time);
        let mut s = station_sign.clone();
        s.push_str(&q.band.to_ascii_uppercase());
        s.push_str(&q.band_rx.to_ascii_uppercase());
        s.push_str(&q.call.to_ascii_uppercase());
        if let Some(f) = &freq {
            s.push_str(f);
        }
        if let Some(f) = &freq_rx {
            s.push_str(f);
        }
        if !q.mode.is_empty() && q.mode != "0" {
            s.push_str(&mode);
        }
        s.push_str(&q.prop.to_ascii_uppercase());
        s.push_str(&q.date);
        s.push_str(&time_z);
        s.push_str(&sat.to_ascii_uppercase());
        let Some(sig) = sign(&s).filter(|g| !g.is_empty()) else {
            continue;
        };
        written.push(q.id);
        let raw = |name: &str, v: &str| {
            if v.is_empty() {
                "\n".to_string()
            } else {
                format!("<{name}:{}>{}\n", v.len(), v.to_ascii_uppercase())
            }
        };
        out.push_str("<Rec_Type:8>tCONTACT\n<STATION_UID:1>1\n");
        out.push_str(&format!("{}\n", field("CALL", &q.call)));
        out.push_str(&format!("<BAND:{}>{}\n", q.band.len(), q.band.to_ascii_uppercase()));
        out.push_str(&format!("{}\n", field("MODE", &mode)));
        out.push_str(&opt("FREQ", freq.as_deref().unwrap_or("")));
        out.push_str(&opt("FREQ_RX", freq_rx.as_deref().unwrap_or("")));
        out.push_str(&raw("PROP_MODE", &q.prop));
        out.push_str(&raw("SAT_NAME", &sat));
        out.push_str(&raw("BAND_RX", &q.band_rx));
        out.push_str(&format!("{}\n", field("QSO_DATE", &q.date)));
        out.push_str(&format!("{}\n", field("QSO_TIME", &time_z)));
        out.push_str(&format!("<SIGN_LOTW_V2.0:{}:6>{sig}\n", sig.len() + 1));
        out.push_str(&format!("{}\n", field("SIGNDATA", &s)));
        out.push_str("<EOR>\n\n");
    }
    (out, written)
}

/// The file gzipped, as it goes to LoTW (the most compression).
pub fn gzip(text: &str) -> Vec<u8> {
    let mut e = flate2::GzBuilder::new()
        .operating_system(3)
        .write(Vec::new(), flate2::Compression::best());
    let _ = e.write_all(text.as_bytes());
    e.finish().unwrap_or_default()
}

/// LoTW's answer to an upload: whether it took the file.
pub fn accepted(body: &str) -> bool {
    body.contains("<!-- .UPL. accepted -->")
}

// ---------------------------------------------------------------------------------------------------------------
// Sending

use super::Outcome;
use crate::App;
use station::adif::Fields;
use station::logbook::Logbook;
use station::lotw::LotwCert;
use station::upload::{Job, Service};

const UPLOAD: &str = "https://lotw.arrl.org/lotw/upload";
/// QSOs in one file, at most.
pub const BATCH: usize = 500;

fn val<'a>(f: &'a Fields, k: &str) -> &'a str {
    f.get(k).map(|s| s.trim()).unwrap_or("")
}

/// A QSO's station: its callsign (the logbook's, as the reference signs with its station location's callsign; a
/// logbook without one, the QSO's STATION_CALLSIGN, else the account's) and where
/// it was: the logbook's, as the reference signs with its station location's (its LoTW settings: DXCC entity, CQ
/// and ITU zones, state, county, IOTA; its locator), and for each the logbook doesn't give, the QSO's MY_ field.
pub fn station_of(f: &Fields, book: &Logbook, s: &Service) -> (String, Station) {
    let call = [
        book.station_call.trim(),
        val(f, "STATION_CALLSIGN"),
        s.callsign().trim(),
    ]
    .into_iter()
    .find(|c| !c.is_empty())
    .unwrap_or("")
    .to_ascii_uppercase();
    let or = |field: &str, k: &str| {
        let v = s.text(k);
        if v.is_empty() { val(f, field).to_string() } else { v }
    };
    // (ADIF's county is "ST,County": LoTW's is the county)
    let cnty = match s.text("cnty") {
        c if c.is_empty() => {
            let c = val(f, "MY_CNTY");
            c.split_once(',').map_or(c, |(_, n)| n).trim().to_string()
        }
        c => c,
    };
    let dxcc = or("MY_DXCC", "dxcc");
    let st = Station {
        canada: dxcc == "1",
        dxcc,
        state: or("MY_STATE", "state"),
        cnty,
        grid: if book.my_grid.trim().is_empty() {
            val(f, "MY_GRIDSQUARE").to_string()
        } else {
            book.my_grid.trim().to_string()
        },
        iota: or("MY_IOTA", "iota"),
        cq: or("MY_CQ_ZONE", "cq"),
        itu: or("MY_ITU_ZONE", "itu"),
    };
    (call, st)
}

/// A QSO as it's signed (None: its date or time can't be read).
pub fn qso_of(id: i64, f: &Fields) -> Option<Qso> {
    let d = val(f, "QSO_DATE");
    let t = val(f, "TIME_ON");
    if d.len() != 8 || !(t.len() == 4 || t.len() == 6) || !d.bytes().chain(t.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hz = |k: &str| station::cabrillo::freq_hz(val(f, k));
    Some(Qso {
        id,
        call: val(f, "CALL").to_string(),
        band: val(f, "BAND").to_string(),
        band_rx: val(f, "BAND_RX").to_string(),
        date: format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..]),
        time: format!("{}:{}:{}", &t[..2], &t[2..4], if t.len() == 6 { &t[4..] } else { "00" }),
        mode: val(f, "MODE").to_string(),
        submode: val(f, "SUBMODE").to_string(),
        freq_hz: hz("FREQ"),
        freq_rx_hz: hz("FREQ_RX"),
        sat: val(f, "SAT_NAME").to_string(),
        prop: val(f, "PROP_MODE").to_string(),
    })
}

/// QSOs to sign with one certificate, from one station: the jobs' (their places in what was given), newest first.
#[derive(Debug, Clone)]
pub struct Group {
    pub cert: LotwCert,
    pub callsign: String,
    pub station: Station,
    pub qsos: Vec<(usize, Qso)>,
}

/// What's done with a job without sending it: dropped (LoTW has it already), or an outcome.
#[derive(Debug)]
pub enum Verdict {
    Drop,
    Now(Outcome),
}

/// A UTC time as text, to the second ("2026-12-16 18:05:00").
fn when(ms: i64) -> String {
    let (d, t) = station::adif::date_time(ms);
    format!(
        "{}-{}-{} {}:{}:{}",
        &d[..4],
        &d[4..6],
        &d[6..8],
        &t[..2],
        &t[2..4],
        &t[4..6]
    )
}

/// The jobs sorted: each QSO's certificate (by its station's callsign and DXCC entity) and station, those that go
/// in groups of at most `BATCH` (the newest first: the rest wait for the next); the others' verdicts. As the
/// reference picks what to upload: never a QSO LoTW has (LOTW_QSL_SENT Y), nor one by internet or a repeater, nor
/// one outside its certificate's QSO dates, nor any while its certificate isn't valid.
pub fn plan(
    s: &Service,
    book: &Logbook,
    certs: &[LotwCert],
    jobs: &[&Job],
    now_ms: i64,
) -> (Vec<Group>, Vec<(usize, Verdict)>) {
    let mut groups: Vec<Group> = Vec::new();
    let mut verdicts = Vec::new();
    let now = when(now_ms);
    for (i, j) in jobs.iter().enumerate() {
        let f = &j.fields;
        if j.kind != "send" {
            verdicts.push((
                i,
                Verdict::Now(Outcome::Reject("LoTW can't be asked to delete a QSO".into())),
            ));
            continue;
        }
        if val(f, "LOTW_QSL_SENT").eq_ignore_ascii_case("Y") {
            verdicts.push((i, Verdict::Drop));
            continue;
        }
        let Some(q) = qso_of(j.qso.unwrap_or(0), f) else {
            verdicts.push((
                i,
                Verdict::Now(Outcome::Reject("its date or time can't be read".into())),
            ));
            continue;
        };
        if ["INTERNET", "RPT"].contains(&q.prop.to_ascii_uppercase().as_str()) {
            verdicts.push((
                i,
                Verdict::Now(Outcome::Reject(format!(
                    "LoTW doesn't take QSOs made by {} (PROP_MODE)",
                    q.prop.to_ascii_uppercase()
                ))),
            ));
            continue;
        }
        let (call, mut st) = station_of(f, book, s);
        let mine: Vec<&LotwCert> = certs
            .iter()
            .filter(|c| c.callsign.eq_ignore_ascii_case(&call))
            .collect();
        let cert = if st.dxcc.is_empty() {
            match mine.as_slice() {
                [c] => Ok(*c),
                [] => Err(format!(
                    "no callsign certificate for {call}: add its .p12 to the LoTW account"
                )),
                _ => Err(format!(
                    "{call} has certificates for DXCC entities {}: say which the station's in (the logbook's LoTW settings, or the QSO's MY_DXCC)",
                    mine.iter().map(|c| c.dxcc.as_str()).collect::<Vec<_>>().join(", ")
                )),
            }
        } else {
            mine.iter().find(|c| c.dxcc == st.dxcc).copied().ok_or_else(|| {
                if mine.is_empty() {
                    format!("no callsign certificate for {call}: add its .p12 to the LoTW account")
                } else {
                    format!(
                        "no callsign certificate for {call} in DXCC entity {} (its certificates are for {})",
                        st.dxcc,
                        mine.iter().map(|c| c.dxcc.as_str()).collect::<Vec<_>>().join(", ")
                    )
                }
            })
        };
        let cert = match cert {
            Ok(c) => c,
            Err(e) => {
                verdicts.push((i, Verdict::Now(Outcome::Reject(e))));
                continue;
            }
        };
        if st.dxcc.is_empty() {
            st.dxcc = cert.dxcc.clone();
            st.canada = st.dxcc == "1";
        }
        if now <= when(cert.valid_from_ms) {
            verdicts.push((
                i,
                Verdict::Now(Outcome::Retry(format!(
                    "{call}'s certificate isn't valid until {} UTC",
                    when(cert.valid_from_ms)
                ))),
            ));
            continue;
        }
        if now >= when(cert.valid_to_ms) {
            verdicts.push((
                i,
                Verdict::Now(Outcome::Reject(format!(
                    "{call}'s certificate expired {} UTC: renew it in TQSL and add the new .p12",
                    when(cert.valid_to_ms)
                ))),
            ));
            continue;
        }
        let at = format!("{} {}", q.date, q.time);
        if at.as_str() < cert.qso_first.as_str() || at > format!("{} 23:59:59", cert.qso_end) {
            verdicts.push((
                i,
                Verdict::Now(Outcome::Reject(format!(
                    "outside the QSO dates {call}'s certificate signs ({} to {})",
                    cert.qso_first, cert.qso_end
                ))),
            ));
            continue;
        }
        match groups
            .iter_mut()
            .find(|g| g.cert.id == cert.id && g.callsign == call && g.station == st)
        {
            Some(g) => g.qsos.push((i, q)),
            None => groups.push(Group {
                cert: cert.clone(),
                callsign: call,
                station: st,
                qsos: vec![(i, q)],
            }),
        }
    }
    for g in &mut groups {
        g.qsos
            .sort_by(|a, b| (&b.1.date, &b.1.time).cmp(&(&a.1.date, &a.1.time)));
        g.qsos.truncate(BATCH);
    }
    (groups, verdicts)
}

/// The file's name, as LoTW is sent it: the callsign, when, the batch.
pub fn file_name(callsign: &str, now_ms: i64, batch: usize) -> String {
    let mut c = String::new();
    for ch in callsign.to_ascii_lowercase().chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            c.push(ch);
        } else if !c.ends_with('-') {
            c.push('-');
        }
    }
    let t = when(now_ms).replace([' ', ':'], "-");
    format!("{c}-{t}-batch-{batch}-hl2trx.tq8")
}

/// One group signed and sent: each of its QSOs' outcome (by its place in the jobs).
pub fn send(g: &Group, batch: usize, now_ms: i64) -> Vec<(usize, Outcome)> {
    send_to(UPLOAD, g, batch, now_ms)
}

fn send_to(url: &str, g: &Group, batch: usize, now_ms: i64) -> Vec<(usize, Outcome)> {
    let signer = Signer {
        callsign: &g.callsign,
        dxcc: &g.cert.dxcc,
        cert_pem: &g.cert.cert_pem,
    };
    let qsos: Vec<Qso> = g.qsos.iter().map(|(_, q)| q.clone()).collect();
    let (file, written) = tq8(&signer, &g.station, &qsos, &|t| sign(&g.cert.key_der, t));
    let unsigned = || Outcome::Reject("it couldn't be signed with the certificate's key".into());
    let place = |id: i64| g.qsos.iter().find(|(_, q)| q.id == id).map(|(i, _)| *i);
    let mut out: Vec<(usize, Outcome)> = g
        .qsos
        .iter()
        .filter(|(_, q)| !written.contains(&q.id))
        .map(|(i, _)| (*i, unsigned()))
        .collect();
    if written.is_empty() {
        return out;
    }
    let gz = gzip(&file);
    let o = match super::services::post_file(
        "LoTW",
        url,
        &[],
        "upfile",
        &file_name(&g.cert.callsign, now_ms, batch),
        "application/octet-stream",
        &gz,
        300,
    ) {
        Err(e) => Outcome::Retry(e),
        Ok(a) if accepted(&a.body) => Outcome::Sent(serde_json::Map::new()),
        Ok(a) if a.status != 200 => Outcome::Retry(format!(
            "LoTW answered HTTP {}: {}",
            a.status,
            super::services::brief(&a.body)
        )),
        Ok(a) => Outcome::Retry(format!(
            "LoTW didn't take the file: {}",
            super::services::brief(&a.body)
        )),
    };
    for id in written {
        if let Some(i) = place(id) {
            out.push((i, super::clone_outcome(&o)));
        }
    }
    out
}

/// The due LoTW jobs of a logbook: sorted, signed and sent, each one's outcome kept. True if anything changed.
pub fn pass(app: &App, s: &Service, jobs: &[Job]) -> bool {
    let db = &app.log.db;
    let (Some(book), Some(account)) = (db.logbook(s.book), s.account_id()) else {
        return false;
    };
    let Some(first) = jobs.first() else { return false };
    let certs = db.lotw_certs(account);
    if certs.is_empty() {
        super::apply(app, s, first, Outcome::Hold("the account has no callsign certificate: add its .p12 (from TQSL: Callsign Certificates, Save the Callsign Certificate File)".into()));
        return true;
    }
    let all: Vec<&Job> = jobs.iter().collect();
    let now = station::now_ms();
    let (groups, verdicts) = plan(s, &book, &certs, &all, now);
    for (i, v) in verdicts {
        match v {
            Verdict::Drop => {
                db.log_job_drop(s.book, "lotw", all[i].id);
            }
            Verdict::Now(o) => {
                if super::apply(app, s, all[i], o) {
                    return true;
                }
            }
        }
    }
    for (n, g) in groups.iter().enumerate() {
        if super::stopping(app) {
            break;
        }
        tracing::info!(
            "uploads: {} QSO(s) of logbook {} to LoTW, signed with {}'s certificate (DXCC {})",
            g.qsos.len(),
            s.book,
            g.cert.callsign,
            g.cert.dxcc
        );
        let outcomes = send(g, n + 1, now);
        if outcomes.iter().any(|(_, o)| matches!(o, Outcome::Sent(_))) {
            db.lotw_cert_uploaded(g.cert.id, station::now_ms());
        }
        for (i, o) in outcomes {
            if super::apply(app, s, all[i], o) {
                return true;
            }
        }
    }
    true
}

/// A certificate as a page may see it (not its key).
pub fn cert_view(c: &LotwCert) -> serde_json::Value {
    serde_json::json!({
        "id": c.id, "callsign": c.callsign, "dxcc": c.dxcc, "name": c.name, "valid_from_ms": c.valid_from_ms,
        "valid_to_ms": c.valid_to_ms, "qso_first": c.qso_first, "qso_end": c.qso_end, "last_upload_ms": c.last_upload_ms,
        "added_ms": c.added_ms,
    })
}

/// A certificate expiring within this is said to be (the reference's 30 days).
pub const EXPIRING_MS: i64 = 30 * 86_400_000;

/// An account's certificates, said for its test: each, and whether it may be used now.
pub fn certs_said(certs: &[LotwCert], now_ms: i64) -> (Vec<String>, bool) {
    let now = when(now_ms);
    let mut any_ok = false;
    let said = certs
        .iter()
        .map(|c| {
            let state = if now <= when(c.valid_from_ms) {
                format!("not valid until {}", &when(c.valid_from_ms)[..10])
            } else if now >= when(c.valid_to_ms) {
                format!("expired {}", &when(c.valid_to_ms)[..10])
            } else if c.valid_to_ms < now_ms + EXPIRING_MS {
                any_ok = true;
                format!("expires soon, {}: renew it in TQSL", &when(c.valid_to_ms)[..10])
            } else {
                any_ok = true;
                format!("valid to {}", &when(c.valid_to_ms)[..10])
            };
            format!(
                "{} (DXCC {}, QSOs {} to {}): {state}",
                c.callsign, c.dxcc, c.qso_first, c.qso_end
            )
        })
        .collect();
    (said, any_ok)
}

#[cfg(test)]
mod tests {
    //! Against a reference implementation's answers (tests/data/lotw_sign_golden.json): the certificates it reads
    //! (and how it reads them), and 300 signed files of stations and QSOs of every shape, signatures included.

    use super::*;
    use serde_json::{Value, json};

    fn golden() -> Value {
        serde_json::from_str(include_str!("../../tests/data/lotw_sign_golden.json")).expect("the golden file")
    }

    fn p12(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/data/p12/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    fn der_of_pem(pem: &str) -> Vec<u8> {
        let b: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
        base64::engine::general_purpose::STANDARD.decode(b).unwrap()
    }

    fn s(v: &Value) -> String {
        match v {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        }
    }

    #[test]
    fn certificates_read_as_the_reference_reads_them() {
        let g = golden();
        for c in g["certs"].as_array().unwrap() {
            let got = read_p12(&p12(c["file"].as_str().unwrap()), c["password"].as_str().unwrap());
            if !c["ok"].as_bool().unwrap() {
                // (the reference's OpenSSL refuses RC2 without its legacy provider: TQSL's "weak" export; read here)
                if c["file"] == "a-legacy.p12" {
                    let r = got.expect("RC2 and 3DES read");
                    assert_eq!(r.callsign, "M9PSY");
                } else {
                    assert!(got.is_err(), "{c}");
                }
                continue;
            }
            let r = got.unwrap_or_else(|e| panic!("{}: {e}", c["file"]));
            let date = |ms: i64| {
                let d = ::time::OffsetDateTime::from_unix_timestamp(ms / 1000).unwrap();
                format!(
                    "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                    d.year(),
                    d.month() as u8,
                    d.day(),
                    d.hour(),
                    d.minute(),
                    d.second()
                )
            };
            assert_eq!(
                (
                    r.callsign.as_str(),
                    r.name.as_str(),
                    r.dxcc.as_str(),
                    r.qso_first.as_str(),
                    r.qso_end.as_str()
                ),
                (
                    s(&c["callsign"]).as_str(),
                    s(&c["name"]).as_str(),
                    s(&c["dxcc"]).as_str(),
                    s(&c["qso_first"]).as_str(),
                    s(&c["qso_end"]).as_str()
                )
            );
            assert_eq!(
                (date(r.valid_from_ms), date(r.valid_to_ms)),
                (s(&c["valid_from"]), s(&c["valid_to"]))
            );
            assert_eq!(r.cert_pem, s(&c["cert"]));
            // (the same key: it signs the same)
            assert_eq!(sign(&r.key_der, "abc"), sign(&der_of_pem(&s(&c["key"])), "abc"));
        }
    }

    #[test]
    fn signed_files_as_the_reference_makes_them() {
        let g = golden();
        let key = der_of_pem(g["key"].as_str().unwrap());
        let pem = s(&g["cert_pem"]);
        for (i, c) in g["tq8"].as_array().unwrap().iter().enumerate() {
            let sp = &c["station"];
            let st = Station {
                dxcc: s(&sp["station_dxcc"]),
                state: s(&sp["state"]),
                cnty: s(&sp["station_cnty"]),
                canada: sp["station_country"] == "CANADA",
                grid: s(&sp["station_gridsquare"]),
                iota: s(&sp["station_iota"]),
                cq: s(&sp["station_cq"]),
                itu: s(&sp["station_itu"]),
            };
            let qsos: Vec<Qso> = c["qsos"]
                .as_array()
                .unwrap()
                .iter()
                .map(|q| {
                    let t = s(&q["COL_TIME_ON"]);
                    let hz = |v: &Value| s(v).parse::<u64>().ok();
                    Qso {
                        id: q["COL_PRIMARY_KEY"].as_i64().unwrap(),
                        call: s(&q["COL_CALL"]),
                        band: s(&q["COL_BAND"]),
                        band_rx: s(&q["COL_BAND_RX"]),
                        date: t[..10].into(),
                        time: t[11..].into(),
                        mode: s(&q["COL_MODE"]),
                        submode: s(&q["COL_SUBMODE"]),
                        freq_hz: hz(&q["COL_FREQ"]),
                        freq_rx_hz: hz(&q["COL_FREQ_RX"]),
                        sat: s(&q["COL_SAT_NAME"]),
                        prop: s(&q["COL_PROP_MODE"]),
                    }
                })
                .collect();
            let signer = Signer {
                callsign: c["cert"]["callsign"].as_str().unwrap(),
                dxcc: c["cert"]["dxcc"].as_str().unwrap(),
                cert_pem: &pem,
            };
            let (out, written) = tq8(&signer, &st, &qsos, &|t| sign(&key, t));
            let want = c["out"].as_str().unwrap();
            if out != want {
                let at = out
                    .bytes()
                    .zip(want.bytes())
                    .position(|(a, b)| a != b)
                    .unwrap_or(out.len().min(want.len()));
                panic!(
                    "case {i}: differs at {at}:\n--- here\n{}\n--- reference\n{}",
                    &out[at.saturating_sub(200)..(at + 200).min(out.len())],
                    &want[at.saturating_sub(200)..(at + 200).min(want.len())]
                );
            }
            assert_eq!(
                written,
                c["written"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_i64().unwrap())
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn what_isnt_a_certificate() {
        assert!(not_a_certificate("x.tq8", b"").is_some());
        assert!(not_a_certificate("x.p12", &[0x1f, 0x8b, 0]).is_some());
        assert!(not_a_certificate("log.txt", b"ADIF export <EOH> <call:4>G4AB<eor>").is_some());
        assert!(not_a_certificate("m9psy.p12", &p12("a-modern.p12")).is_none());
        assert!(read_p12(b"rubbish", "").is_err());
        assert!(accepted("<html><!-- .UPL. accepted --></html>") && !accepted("<!-- .UPL. rejected -->"));
        assert_eq!(
            (
                mhz_text(14_074_000),
                mhz_text(14_000_000),
                mhz_text(432_065_001),
                mhz_text(10_368_100_000)
            ),
            ("14.074".into(), "14".into(), "432.065001".into(), "10368.1".into())
        );
    }

    // -----------------------------------------------------------------------------------------------------------
    // Sending

    fn cert(id: i64, call: &str, dxcc: &str) -> LotwCert {
        let g = golden();
        let key = der_of_pem(g["key"].as_str().unwrap());
        LotwCert {
            id,
            account: 1,
            callsign: call.into(),
            dxcc: dxcc.into(),
            valid_from_ms: 1_577_836_800_000, // 2020-01-01
            valid_to_ms: 2_000_000_000_000,   // 2033
            qso_first: "2020-01-01".into(),
            qso_end: "2030-12-31".into(),
            cert_pem: s(&g["cert_pem"]),
            key_der: key,
            ..Default::default()
        }
    }

    fn job(id: i64, f: &[(&str, &str)]) -> Job {
        Job {
            id,
            book: 1,
            qso: Some(id * 10),
            service: "lotw".into(),
            kind: "send".into(),
            fields: f.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            ..Default::default()
        }
    }

    fn base(call: &str, date: &str, time: &str) -> Vec<(&'static str, String)> {
        vec![
            ("CALL", call.into()),
            ("BAND", "20m".into()),
            ("MODE", "FT8".into()),
            ("FREQ", "14.074".into()),
            ("QSO_DATE", date.into()),
            ("TIME_ON", time.into()),
            ("STATION_CALLSIGN", "M9PSY".into()),
        ]
    }

    fn j(id: i64, f: Vec<(&'static str, String)>) -> Job {
        let v: Vec<(&str, &str)> = f.iter().map(|(k, v)| (*k, v.as_str())).collect();
        job(id, &v)
    }

    fn book() -> Logbook {
        Logbook {
            id: 1,
            station_call: "M9PSY".into(),
            my_grid: "IO86ha".into(),
            ..Default::default()
        }
    }

    fn svc(config: serde_json::Value) -> Service {
        Service {
            book: 1,
            service: "lotw".into(),
            config: config.as_object().unwrap().clone(),
            account: None,
        }
    }

    fn kind(v: &Verdict) -> String {
        match v {
            Verdict::Drop => "drop".into(),
            Verdict::Now(Outcome::Sent(_)) => "sent".into(),
            Verdict::Now(Outcome::Retry(m)) => format!("retry: {m}"),
            Verdict::Now(Outcome::Reject(m)) => format!("reject: {m}"),
            Verdict::Now(Outcome::Hold(m)) => format!("hold: {m}"),
        }
    }

    const NOW: i64 = 1_765_000_000_000; // 2025-12-06

    #[test]
    fn a_qso_and_its_station() {
        let f: Fields = [
            ("QSO_DATE", "20251206"),
            ("TIME_ON", "1203"),
            ("FREQ", "7.0745"),
            ("CALL", "G4ABC"),
            ("MY_CNTY", "CT,Hartford"),
            ("MY_STATE", "CT"),
            ("MY_DXCC", "291"),
            ("STATION_CALLSIGN", "k1abc"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let q = qso_of(5, &f).unwrap();
        assert_eq!(
            (q.date.as_str(), q.time.as_str(), q.freq_hz),
            ("2025-12-06", "12:03:00", Some(7_074_500))
        );
        let (call, st) = station_of(&f, &book(), &svc(json!({ "cq": "14", "state": "XX" })));
        assert_eq!(call, "M9PSY", "the logbook's, as the reference's station location's");
        let (call, _) = station_of(
            &f,
            &Logbook {
                station_call: String::new(),
                ..book()
            },
            &svc(json!({})),
        );
        assert_eq!(call, "K1ABC", "a logbook without one: the QSO's");
        assert_eq!(
            st,
            Station {
                dxcc: "291".into(),
                state: "XX".into(),
                cnty: "Hartford".into(),
                canada: false,
                grid: "IO86ha".into(),
                iota: "".into(),
                cq: "14".into(),
                itu: "".into()
            },
            "the logbook's first (its station location), the QSO's where it gives none"
        );
        let mut f2 = f.clone();
        f2.insert("TIME_ON".into(), "12".into());
        assert!(qso_of(1, &f2).is_none());
        assert_eq!(
            file_name("GB2HL2/P", NOW, 2),
            "gb2hl2-p-2025-12-06-05-46-40-batch-2-hl2trx.tq8"
        );
    }

    #[test]
    fn what_goes_and_what_doesnt() {
        let certs = [
            cert(1, "M9PSY", "223"),
            cert(2, "K1ABC", "291"),
            cert(3, "K1ABC", "6"),
            cert(4, "OLD", "223"),
        ];
        let mut old = cert(4, "OLD", "223");
        old.valid_to_ms = NOW - 1000;
        let certs = [certs[0].clone(), certs[1].clone(), certs[2].clone(), old];
        let mut jobs = vec![
            j(1, base("G4ABC", "20251201", "1200")),
            j(2, base("G4ABD", "20251202", "120000")),
            j(
                3,
                [base("G4ABE", "20251203", "1200"), vec![("LOTW_QSL_SENT", "Y".into())]].concat(),
            ),
            j(
                4,
                [
                    base("G4ABF", "20251203", "1200"),
                    vec![("PROP_MODE", "internet".into())],
                ]
                .concat(),
            ),
            j(5, base("G4ABG", "20191231", "2359")),
            j(
                6,
                [
                    base("G4ABH", "20251203", "1200"),
                    vec![("STATION_CALLSIGN", "K1ABC".into())],
                ]
                .concat(),
            ),
            j(
                7,
                [
                    base("G4ABI", "20251203", "1200"),
                    vec![("STATION_CALLSIGN", "K1ABC".into()), ("MY_DXCC", "291".into())],
                ]
                .concat(),
            ),
            j(
                8,
                [
                    base("G4ABJ", "20251203", "1200"),
                    vec![("STATION_CALLSIGN", "G9XYZ".into())],
                ]
                .concat(),
            ),
            j(
                9,
                [
                    base("G4ABK", "20251203", "1200"),
                    vec![("STATION_CALLSIGN", "OLD".into())],
                ]
                .concat(),
            ),
            j(
                10,
                [
                    base("G4ABL", "20251203", "1200"),
                    vec![("MY_GRIDSQUARE", "IO85".into())],
                ]
                .concat(),
            ),
            j(11, base("G4ABM", "2025120", "1200")),
            j(
                12,
                [
                    base("G4ABN", "20251203", "1200"),
                    vec![("STATION_CALLSIGN", "K1ABC".into()), ("MY_DXCC", "1".into())],
                ]
                .concat(),
            ),
        ];
        jobs.push(job(13, &[]));
        jobs[12].kind = "delete".into();
        let all: Vec<&Job> = jobs.iter().collect();
        // (a logbook without a callsign: each QSO's STATION_CALLSIGN chooses)
        let any = Logbook {
            station_call: String::new(),
            ..book()
        };
        let (groups, verdicts) = plan(&svc(json!({})), &any, &certs, &all, NOW);
        let v: Vec<(i64, String)> = verdicts.iter().map(|(i, v)| (all[*i].id, kind(v))).collect();
        let said = |id: i64| {
            v.iter()
                .find(|(i, _)| *i == id)
                .map(|(_, k)| k.clone())
                .unwrap_or_default()
        };
        assert_eq!(said(3), "drop");
        assert!(
            said(4).starts_with("reject: LoTW doesn't take QSOs made by INTERNET"),
            "{}",
            said(4)
        );
        assert!(
            said(5).starts_with("reject: outside the QSO dates M9PSY's certificate signs (2020-01-01 to 2030-12-31)"),
            "{}",
            said(5)
        );
        assert!(said(6).contains("certificates for DXCC entities 291, 6"), "{}", said(6));
        assert!(
            said(8).starts_with("reject: no callsign certificate for G9XYZ"),
            "{}",
            said(8)
        );
        assert!(said(9).contains("OLD's certificate expired 2025-12-06"), "{}", said(9));
        assert!(said(11).contains("date or time"), "{}", said(11));
        assert!(
            said(12).contains("in DXCC entity 1 (its certificates are for 291, 6)"),
            "{}",
            said(12)
        );
        assert!(said(13).contains("delete"), "{}", said(13));
        // (the logbook's locator for all: one file for each certificate; the newest first in each)
        let g: Vec<(String, String, String, Vec<i64>)> = groups
            .iter()
            .map(|g| {
                (
                    g.callsign.clone(),
                    g.cert.dxcc.clone(),
                    g.station.grid.clone(),
                    g.qsos.iter().map(|(i, _)| all[*i].id).collect(),
                )
            })
            .collect();
        assert_eq!(
            g,
            [
                ("M9PSY".into(), "223".into(), "IO86ha".into(), vec![10, 2, 1]),
                ("K1ABC".into(), "291".into(), "IO86ha".into(), vec![7]),
            ]
        );
        // (a logbook without one: each QSO's own, M9PSY's from two places then two files)
        let no_grid = Logbook {
            my_grid: String::new(),
            ..any.clone()
        };
        let (g2, _) = plan(&svc(json!({})), &no_grid, &certs, &all, NOW);
        assert_eq!(
            g2.iter()
                .map(|g| (g.station.grid.clone(), g.qsos.len()))
                .collect::<Vec<_>>(),
            [("".into(), 2), ("".into(), 1), ("IO85".into(), 1)]
        );
        assert_eq!(
            groups[0].station.dxcc, "223",
            "the certificate's entity, the logbook giving none"
        );
        // (a logbook's entity given: its certificate; not yet valid: later)
        let mut soon = cert(1, "M9PSY", "223");
        soon.valid_from_ms = NOW + 1000;
        let (groups, verdicts) = plan(&svc(json!({ "dxcc": "223" })), &book(), &[soon], &all[..1], NOW);
        assert!(
            groups.is_empty() && kind(&verdicts[0].1).starts_with("retry: M9PSY's certificate isn't valid until"),
            "{verdicts:?}"
        );
    }

    #[test]
    fn at_most_a_batch_the_newest_first() {
        let jobs: Vec<Job> = (0..BATCH as i64 + 20)
            .map(|n| {
                j(
                    n + 1,
                    base("G4ABC", &format!("2025{:02}{:02}", 1 + n / 28 % 12, 1 + n % 28), "1200"),
                )
            })
            .collect();
        let all: Vec<&Job> = jobs.iter().collect();
        let (groups, verdicts) = plan(&svc(json!({})), &book(), &[cert(1, "M9PSY", "223")], &all, NOW);
        assert!(verdicts.is_empty());
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].qsos.len(), BATCH);
        let d: Vec<String> = groups[0]
            .qsos
            .iter()
            .map(|(_, q)| format!("{} {}", q.date, q.time))
            .collect();
        assert!(d.windows(2).all(|w| w[0] >= w[1]));
    }

    /// A server that answers one request with `body`, and gives back what it was sent.
    fn upload_server(status: u16, body: &'static str) -> (String, std::thread::JoinHandle<Vec<u8>>) {
        use std::io::{BufRead, BufReader, Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/lotw/upload", l.local_addr().unwrap());
        let h = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut head = Vec::new();
            let mut length = 0;
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                if h.trim().is_empty() {
                    break;
                }
                if let Some((k, v)) = h.split_once(':')
                    && k.eq_ignore_ascii_case("content-length")
                {
                    length = v.trim().parse().unwrap_or(0);
                }
                head.extend_from_slice(h.as_bytes());
            }
            let mut b = vec![0; length];
            r.read_exact(&mut b).unwrap();
            write!(
                s,
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            head.extend_from_slice(b"\r\n");
            head.extend_from_slice(&b);
            head
        });
        (url, h)
    }

    #[test]
    fn a_file_sent_and_its_answer() {
        let jobs = [
            j(1, base("G4ABC", "20251201", "1200")),
            j(2, base("G4ABD", "20251202", "1200")),
        ];
        let all: Vec<&Job> = jobs.iter().collect();
        let (groups, _) = plan(&svc(json!({})), &book(), &[cert(1, "M9PSY", "223")], &all, NOW);
        let (url, h) = upload_server(200, "<html><!-- .UPL. accepted --> File queued for processing</html>");
        let out = send_to(&url, &groups[0], 1, NOW);
        assert_eq!(
            out.iter()
                .map(|(i, o)| (*i, matches!(o, Outcome::Sent(_))))
                .collect::<Vec<_>>(),
            [(1, true), (0, true)]
        );
        let req = h.join().unwrap();
        let text = String::from_utf8_lossy(&req);
        assert!(text.starts_with("POST /lotw/upload"), "{text}");
        assert!(text.contains("name=\"upfile\"; filename=\"m9psy-2025-12-06-05-46-40-batch-1-hl2trx.tq8\"\r\nContent-Type: application/octet-stream"), "{text}");
        // (the file: gzipped, the same as signed here)
        let at = req.windows(2).position(|w| w == [0x1f, 0x8b]).unwrap();
        let mut plain = String::new();
        std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(&req[at..]), &mut plain).unwrap();
        let qsos: Vec<Qso> = groups[0].qsos.iter().map(|(_, q)| q.clone()).collect();
        let want = tq8(
            &Signer {
                callsign: "M9PSY",
                dxcc: "223",
                cert_pem: &groups[0].cert.cert_pem,
            },
            &groups[0].station,
            &qsos,
            &|t| sign(&groups[0].cert.key_der, t),
        )
        .0;
        assert_eq!(plain, want);
        assert!(
            plain.contains("<CALL:5>M9PSY\n<DXCC:3>223\n")
                && plain.contains("<GRIDSQUARE:6>IO86HA\n")
                && plain.contains("<FREQ:6>14.074\n"),
            "{plain}"
        );
        // (not taken: later)
        let (url, h) = upload_server(200, "<html><!-- .UPL. rejected --> Bad file</html>");
        let out = send_to(&url, &groups[0], 1, NOW);
        h.join().unwrap();
        assert!(
            out.iter()
                .all(|(_, o)| matches!(o, Outcome::Retry(m) if m.contains("Bad file"))),
            "{out:?}"
        );
        // (a key that can't sign: that QSO not sent, nothing asked)
        let mut g = groups[0].clone();
        g.cert.key_der = vec![1, 2, 3];
        let out = send_to("http://127.0.0.1:9/x", &g, 1, NOW);
        assert!(
            out.iter()
                .all(|(_, o)| matches!(o, Outcome::Reject(m) if m.contains("signed"))),
            "{out:?}"
        );
    }
}
