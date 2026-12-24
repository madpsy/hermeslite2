use super::*;

/// 2026-12-24 12:30:15 UTC.
const T: i64 = 1_798_115_415_000;
const ME: Who = Who { id: "0123456789abcdef", name: "M0XYZ/P home" };

fn heard(message: &str, snr: i32, dt: f32, freq: f32) -> FtHeard {
    FtHeard { snr, dt, freq, message: message.into(), low_confidence: false, ap: 0 }
}

fn cycle(period_ms: i64, ft: Vec<FtHeard>) -> Cycle {
    Cycle { mode: "FT8".into(), dial_hz: 14_074_000.0, period_ms, ft, wspr: vec![] }
}

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(name: &str) -> (Dir, FtFiles) {
    let d = std::env::temp_dir().join(format!("hl2trx-ftfiles-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    (Dir(d.clone()), FtFiles::new(d))
}

fn read(f: &FtFiles, name: &str) -> String {
    std::fs::read_to_string(f.dir(ME).join(name)).unwrap_or_default()
}

/// The decoder's own lines (jt9's, its Fortran formats), and what they're made of: each must come out as WSJT-X makes
/// a line of the same one: the time, the dial (`%10.3f`), `Rx`, the mode in 6, then jt9's line without its time and
/// mode sign, the spaces at the end off.
#[test]
fn a_decode_s_line_is_wsjtx_s_byte_for_byte() {
    let lines: Vec<serde_json::Value> = serde_json::from_str(include_str!("ftfiles_lines.json")).unwrap();
    let mut ap = 0;
    for l in &lines {
        let g = |k: &str| l[k].as_str().unwrap().to_string();
        let n = |k: &str| l[k].as_f64().unwrap();
        let d = FtHeard {
            snr: n("snr") as i32,
            dt: n("dt") as f32,
            freq: n("freq") as f32,
            message: g("message"),
            low_confidence: l["low"].as_bool().unwrap(),
            ap: n("ap") as u8,
        };
        let raw = g("line");
        let body = format!("{}{}", &raw[6..21], &raw[24..]);
        let want = format!("261224_123015{:10.3} Rx {:<6}{body}", 14.074, g("mode"));
        assert_eq!(rx_line(T, 14_074_000.0, &g("mode"), &d), want.trim_end(), "{raw:?}");
        ap += (d.ap != 0) as u32;
    }
    assert!(lines.len() > 50 && ap > 5, "{} {ap}", lines.len());
}

#[test]
fn the_columns_written_out() {
    let mut d = heard("CQ K1ABC FN42", -12, 0.3, 1234.4);
    let l = rx_line(T, 14_074_000.0, "FT8", &d);
    assert_eq!(l, "261224_123015    14.074 Rx FT8    -12  0.3 1234 CQ K1ABC FN42");
    d.ap = 1;
    d.low_confidence = true;
    let l = rx_line(T, 144_174_000.0, "FT4", &d);
    assert_eq!(l, "261224_123015   144.174 Rx FT4    -12  0.3 1234 CQ K1ABC FN42                       ? a1");
    assert_eq!(
        tx_line(T, 14_074_000.0, "FT8", 1500.0, "CQ W9XYZ EN37"),
        "261224_123015    14.074 Tx FT8      0  0.0 1500 CQ W9XYZ EN37"
    );
    // FT4's half seconds dropped, as WSJT-X's stamp drops them
    assert_eq!(stamp(T + 7_500), "261224_123022");
}

#[test]
fn off_unless_asked_for() {
    let off = Config { all: false, wav: Wav::Off, limit: 1_000_000_000 };
    for j in [None, Some(""), Some("nonsense"), Some("[]"), Some("{}"), Some(r#"{"all":"yes","wav":"some","mb":-1}"#)] {
        assert_eq!(Config::parse(j), off, "{j:?}");
    }
    let c = Config::parse(Some(r#"{"all":true,"wav":"decodes","mb":200}"#));
    assert_eq!(c, Config { all: true, wav: Wav::Decodes, limit: 200_000_000 });
    assert_eq!(Config::parse(Some(r#"{"wav":"all","mb":1}"#)).limit, 50_000_000);
    assert_eq!(Config::parse(Some(r#"{"wav":"all","mb":99999999999}"#)).limit, 100_000_000_000);
}

#[test]
fn split_by_month_at_midnight_utc() {
    let (_d, f) = scratch("month");
    let own = OwnCalls::new(&["M0XYZ"]);
    // 2026-12-31 23:59:45, then the new year
    let last = 1_798_761_585_000;
    f.heard(ME, &cycle(last, vec![heard("CQ K1ABC FN42", -1, 0.1, 800.0)]), &own);
    f.heard(ME, &cycle(last + 15_000, vec![heard("CQ K1ABC FN42", -2, 0.1, 800.0)]), &own);
    f.sent(ME, 7, last + 30_000, 14_074_000.0, "FT8", 1500.0, "K1ABC M0XYZ IO91");
    assert_eq!(
        read(&f, "2026-12-ALL.TXT"),
        format!("261231_235945    14.074 Rx FT8     -1  0.1  800 CQ K1ABC FN42{EOL}")
    );
    assert_eq!(
        read(&f, "2027-01-ALL.TXT"),
        format!(
            "270101_000000    14.074 Rx FT8     -2  0.1  800 CQ K1ABC FN42{EOL}\
             270101_000015    14.074 Tx FT8      0  0.0 1500 K1ABC M0XYZ IO91{EOL}"
        )
    );
}

#[test]
fn a_message_once_a_cycle_whoever_sends_it() {
    let (_d, f) = scratch("once");
    let own = OwnCalls::new(&["M0XYZ"]);
    let n = |f: &FtFiles| read(f, "2026-12-ALL.TXT").lines().count();
    let a = heard("CQ K1ABC FN42", -1, 0.1, 800.0);
    f.heard(ME, &cycle(T, vec![a.clone(), a.clone()]), &own);
    assert_eq!(n(&f), 1, "twice in a cycle: once");
    f.heard(ME, &cycle(T, vec![a.clone()]), &own);
    assert_eq!(n(&f), 1, "another page's, or sent again");
    // another page's of the same receiver, with one more: only that one
    f.heard(ME, &cycle(T, vec![a.clone(), heard("K1ABC W9XYZ EN37", -20, 0.2, 1100.0)]), &own);
    assert_eq!(n(&f), 2);
    // the next cycle, another dial, another mode: each its own
    f.heard(ME, &cycle(T + 15_000, vec![a.clone()]), &own);
    f.heard(ME, &Cycle { dial_hz: 7_074_000.0, ..cycle(T, vec![a.clone()]) }, &own);
    f.heard(ME, &Cycle { mode: "FT4".into(), ..cycle(T, vec![a.clone()]) }, &own);
    assert_eq!(n(&f), 5);
    // not this station's own signal, an empty message, one with a line break in it, WSPR, or no dial
    f.heard(
        ME,
        &cycle(T, vec![heard("CQ M0XYZ IO91", 30, 0.0, 1.0), heard("  ", 0, 0.0, 1.0), heard("CQ\nX", 0, 0.0, 1.0)]),
        &own,
    );
    f.heard(ME, &Cycle { mode: "WSPR".into(), ..cycle(T, vec![a.clone()]) }, &own);
    f.heard(ME, &Cycle { dial_hz: f64::NAN, ..cycle(T, vec![a.clone()]) }, &own);
    f.heard(ME, &cycle(T + 30_000, vec![]), &own);
    assert_eq!(n(&f), 5);
    // another session's own file
    let other = Who { id: "fedcba9876543210", name: "M0XYZ/P home" };
    f.heard(other, &cycle(T, vec![a]), &own);
    assert_ne!(f.dir(other), f.dir(ME));
    assert_eq!(n(&f), 5);
}

#[test]
fn a_transmission_once_and_again_when_changed() {
    let (_d, f) = scratch("tx");
    for (id, text) in [(1, "CQ M0XYZ IO91"), (1, "CQ M0XYZ IO91"), (1, "K1ABC M0XYZ IO91"), (2, "K1ABC M0XYZ IO91")] {
        f.sent(ME, id, T, 14_074_000.0, "FT8", 1500.0, text);
    }
    let l = read(&f, "2026-12-ALL.TXT");
    assert_eq!(
        l.lines().map(|l| &l[48..]).collect::<Vec<_>>(),
        ["CQ M0XYZ IO91", "K1ABC M0XYZ IO91", "K1ABC M0XYZ IO91"]
    );
}

#[test]
fn a_renamed_session_keeps_its_folder() {
    let (_d, f) = scratch("rename");
    let own = OwnCalls::new(&[]);
    f.heard(ME, &cycle(T, vec![heard("CQ K1ABC FN42", -1, 0.1, 800.0)]), &own);
    let dir = f.dir(ME);
    assert_eq!(dir.file_name().unwrap().to_str().unwrap(), "M0XYZ_P_home-01234567");
    assert_eq!(f.dir(Who { name: "../../etc", ..ME }), dir);
    // (and no name gets out of the folder)
    let odd = f.dir(Who { id: "../../zz", name: "../../etc" });
    assert_eq!(odd.parent(), dir.parent());
}

#[test]
fn a_failed_write_is_said_and_tried_again() {
    let (d, f) = scratch("fail");
    let own = OwnCalls::new(&[]);
    // (its folder's place taken by a file: nothing can be written)
    std::fs::write(&d.0, "x").unwrap();
    let c = cycle(T, vec![heard("CQ K1ABC FN42", -1, 0.1, 800.0)]);
    f.heard(ME, &c, &own);
    assert_ne!(f.status(ME, 1_000)["error"], "");
    assert!(f.save(ME, T, 14_074_000.0, &[0; 100], 1_000).is_err());
    std::fs::remove_file(&d.0).unwrap();
    f.heard(ME, &c, &own);
    assert_eq!(read(&f, "2026-12-ALL.TXT").lines().count(), 1, "the page's resend is written once it can be");
    assert_eq!(f.status(ME, 1_000)["error"], "");
}

fn info<'a>() -> WavInfo<'a> {
    WavInfo { call: "M0XYZ", grid: "IO91", mode: "FT8", dial_hz: 14_074_000.0, dx: "K1ABC", dx_grid: "", written_ms: T }
}

/// A WAV's parts: walked as RIFF says.
fn chunks(w: &[u8]) -> Vec<(String, Vec<u8>)> {
    let u = |a: usize| u32::from_le_bytes(w[a..a + 4].try_into().unwrap()) as usize;
    assert_eq!((&w[..4], &w[8..12], u(4)), (&b"RIFF"[..], &b"WAVE"[..], w.len() - 8));
    let (mut at, mut out) = (12, vec![]);
    while at < w.len() {
        let n = u(at + 4);
        out.push((String::from_utf8(w[at..at + 4].to_vec()).unwrap(), w[at + 8..at + 8 + n].to_vec()));
        at += 8 + n + n % 2;
    }
    assert_eq!(at, w.len());
    out
}

#[test]
fn a_period_s_wav() {
    let pcm: Vec<u8> = (0..180_000i32).flat_map(|n| ((n % 1000 - 500) as i16).to_le_bytes()).collect();
    let w = wav(&pcm, &info());
    let c = chunks(&w);
    assert_eq!(c.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["fmt ", "data", "LIST"]);
    assert_eq!(c[0].1, [1, 0, 1, 0, 0xe0, 0x2e, 0, 0, 0xc0, 0x5d, 0, 0, 2, 0, 16, 0]);
    assert_eq!(c[1].1, pcm);
    assert_eq!(&w[44..44 + pcm.len()], &pcm[..]);
    let said = String::from_utf8_lossy(&c[2].1).replace('\0', "|");
    assert!(said.starts_with("INFOISRC") && said.contains("M0XYZ; IO91|"), "{said}");
    assert!(said.contains("2026-12-24T12:30:15.000Z|"), "{said}");
    assert!(said.contains("Mode=FT8; Freq=14.074000; DXCall=K1ABC; DXGrid=|"), "{said}");
}

#[test]
fn audio_kept_under_its_limit_the_oldest_going_first() {
    let (_d, f) = scratch("limit");
    let b = vec![1u8; 1000];
    let status = |f: &FtFiles| f.status(ME, 3_500)["wav"].clone();
    // (two receivers' same period: a folder a dial)
    f.save(ME, T, 14_074_000.0, &b, 3_500).unwrap();
    f.save(ME, T, 7_074_000.0, &b, 3_500).unwrap();
    f.save(ME, T + 15_000, 14_074_000.0, &b, 3_500).unwrap();
    assert_eq!((status(&f)["files"].as_u64(), status(&f)["bytes"].as_u64()), (Some(3), Some(3000)));
    // the same period again: in its place
    f.save(ME, T + 15_000, 14_074_000.0, &b, 3_500).unwrap();
    assert_eq!(status(&f)["bytes"], 3000);
    f.save(ME, T + 30_000, 14_074_000.0, &b, 3_500).unwrap();
    f.save(ME, T + 45_000, 14_074_000.0, &b, 3_500).unwrap();
    let s = status(&f);
    let names: Vec<_> = s["last"].as_array().unwrap().iter().map(|x| x["path"].as_str().unwrap().to_string()).collect();
    assert_eq!(names, ["14074/261224_123100.wav", "14074/261224_123045.wav", "14074/261224_123030.wav"]);
    assert!(!f.dir(ME).join("save/7074").exists(), "an emptied dial's folder goes too");
    // a smaller limit: kept to at once; the text is never touched, nor a file that isn't one of ours
    f.sent(ME, 1, T, 14_074_000.0, "FT8", 1.0, "CQ M0XYZ IO91");
    std::fs::write(f.dir(ME).join("save/14074/notes.txt"), vec![0; 9000]).unwrap();
    assert_eq!(f.status(ME, 1_000)["wav"]["files"], 1);
    // a server started again reads what's there
    let again = FtFiles::new(f.root.clone());
    assert_eq!(again.status(ME, 9_000)["wav"]["bytes"], 1000);
    again.save(ME, T + 60_000, 14_074_000.0, &b, 1_000).unwrap();
    assert_eq!(again.status(ME, 9_000)["wav"]["files"], 1);
    assert_eq!(again.status(ME, 9_000)["all"][0]["name"], "2026-12-ALL.TXT");
    assert!(f.dir(ME).join("save/14074/notes.txt").exists());
    // cleared, twice; a session removed keeps its text
    again.clear_audio(ME).unwrap();
    again.clear_audio(ME).unwrap();
    assert_eq!(again.status(ME, 9_000)["wav"]["files"], 0);
    again.save(ME, T, 14_074_000.0, &b, 9_000).unwrap();
    again.forget(ME);
    let s = again.status(ME, 9_000);
    assert_eq!((s["wav"]["files"].as_u64(), s["all"].as_array().unwrap().len()), (Some(0), 1));
}

/// On a disk that is really full (a small RAM disk's folder in `HL2TRX_FULL_DISK`; made and filled by the test's
/// runner, there's no portable way to have one): the text keeps no half line, the audio makes room of its own.
#[test]
fn a_full_disk() {
    let Some(d) = std::env::var_os("HL2TRX_FULL_DISK").map(PathBuf::from) else { return };
    let f = FtFiles::new(d.join("decodes"));
    let own = OwnCalls::new(&[]);
    let big = vec![1u8; 300_000];
    f.heard(ME, &cycle(T, vec![heard("CQ K1ABC FN42", -1, 0.1, 800.0)]), &own);
    let before = read(&f, "2026-12-ALL.TXT");
    // the audio: the oldest goes until the new one fits
    let mut n = 0;
    while f.status(ME, u64::MAX)["wav"]["files"] == n {
        f.save(ME, T + n as i64 * 15_000, 14_074_000.0, &big, u64::MAX).unwrap();
        n += 1;
        assert!(n < 1_000, "the disk never filled");
    }
    let s = f.status(ME, u64::MAX);
    assert_eq!(s["wav"]["last"][0]["path"], format!("14074/{}.wav", stamp(T + (n as i64 - 1) * 15_000)));
    assert_eq!(s["error"], "");
    // filled by others to the last byte: the text says so and stays whole
    let hog = d.join("hog");
    let mut h = std::fs::File::create(&hog).unwrap();
    for k in [1 << 20, 1 << 12, 1] {
        while h.write_all(&vec![0u8; k]).and_then(|()| h.sync_data()).is_ok() {}
    }
    let many: Vec<_> = (0..200).map(|i| heard(&format!("CQ K{i}ABC FN42"), -1, 0.1, 800.0)).collect();
    f.heard(ME, &cycle(T + 15_000, many.clone()), &own);
    assert_eq!(f.status(ME, u64::MAX)["error"], "the server's disk is full");
    assert_eq!(read(&f, "2026-12-ALL.TXT"), before);
    drop(h);
    std::fs::remove_file(hog).unwrap();
    f.heard(ME, &cycle(T + 15_000, many), &own);
    assert_eq!(read(&f, "2026-12-ALL.TXT").lines().count(), 201);
    assert_eq!(f.status(ME, u64::MAX)["error"], "");
}

#[test]
fn what_a_page_may_hand_over() {
    let p = |period, mode: &str, dial, dx: &str| {
        serde_json::from_value::<api::Period>(
            serde_json::json!({ "period": period, "mode": mode, "dial": dial, "dx": dx }),
        )
        .unwrap()
    };
    let ok = |p: &api::Period, n| api::check(p, n, T + 20_000).is_ok();
    assert!(ok(&p(T, "FT8", 14_074_000.0, "K1ABC/P"), 360_000));
    assert!(ok(&p(T + 7_500, "FT4", 14_080_000.0, ""), 180_000));
    assert!(ok(&p(T + 3_750, "FT2", 14_084_000.0, ""), 90_000) && !ok(&p(T + 3_750, "FT2", 14_084_000.0, ""), 90_002));
    // (FST4's by its period: T is a minute and a quarter into its two)
    let five = T - T.rem_euclid(300_000);
    assert!(ok(&p(five, "FST4-300", 474_200.0, ""), 7_200_000) && 7_200_000 < api::MAX_WAV);
    assert!(!ok(&p(five + 60_000, "FST4-300", 474_200.0, ""), 7_200_000));
    assert!(!ok(&p(five, "FST4-60", 474_200.0, ""), 1_440_002));
    assert!(!ok(&p(five, "FST4W-300", 474_200.0, ""), 100) && !ok(&p(five, "FST4", 474_200.0, ""), 100));
    for (bad, n) in [
        (p(T, "FT8", 14_074_000.0, ""), 0),
        (p(T, "FT8", 14_074_000.0, ""), 1001),
        (p(T, "FT8", 14_074_000.0, ""), 360_002),
        (p(T, "FT4", 14_074_000.0, ""), 180_002),
        (p(T, "WSPR", 14_074_000.0, ""), 1000),
        (p(T + 1, "FT8", 14_074_000.0, ""), 1000),
        (p(T + 7_500, "FT8", 14_074_000.0, ""), 1000),
        (p(T - 7_200_000, "FT8", 14_074_000.0, ""), 1000),
        (p(T + 600_000, "FT8", 14_074_000.0, ""), 1000),
        (p(T, "FT8", -1.0, ""), 1000),
        (p(T, "FT8", 1e300, ""), 1000),
        (p(T, "FT8", 14_074_000.0, "../x"), 1000),
        (p(T, "FT8", 14_074_000.0, "A;B"), 1000),
    ] {
        assert!(!ok(&bad, n));
    }
    // (only this folder's own names are read back)
    assert!(is_month_file("2026-12-ALL.TXT") && is_wav("261224_123015.wav"));
    for n in [
        "",
        "../../../a.TXT",
        "2026-12-ALL.TX/",
        "é26-12-ALL.TXT",
        "hl2trx.db",
        "261224_1230é5.wav",
        "261224/123015.wav",
    ] {
        assert!(!is_month_file(n) && !is_wav(n), "{n}");
    }
}
