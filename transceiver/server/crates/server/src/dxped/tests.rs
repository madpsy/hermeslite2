use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// A slice of the real feed, for the cases that bite: a run in one month, across months, across a year; a prefix
/// whose call the text goes on to give, and one whose text never does; an operation's own page, a grid and an IOTA
/// reference; the "By <call> fm <place>" every announcement opens with; a javascript: link.
const FIXTURE: &str = r#"<?xml version="1.0" ?>
<rss version="2.0">
<channel>
<title>ADXO</title>

<item>
<title>Namibia: Aug 25-Oct 10, 2026 -- V51WH -- QSL via: DK2WH</title>
<description>
Aug 25-Oct 10, 2026 --
Namibia --
V51WH --
QSL: DK2WH --
Source: MM0NDX (Jul 5, 2026) --
By DK2WH fm nr Omaruru; 160-6m, incl 60m; QRV as V55Y in CQWW RTTY Contest
</description>
<link>http://www.ng3k.com/Misc/adxo.html</link>
</item>

<item>
<title>Papua New Guinea: Aug 29-Sep 8, 2026 -- P29YY -- QSL via: LoTW</title>
<description>
Aug 29-Sep 8, 2026 --
Papua New Guinea --
P29YY --
QSL: LoTW --
Source: 425DXN (Aug 28, 2026) --
By OH7O fm Kavieng, New Ireland I (IOTA OC-008, QI57jk); 80-10m, perhaps 160m; SSB FT8, QRS CW by request (not during pileups)
</description>
<link>https://oh7o.com/p29yy/</link>
</item>

<item>
<title>Iceland: Aug 30-Sep 13, 2026 -- TF -- QSL via: LoTW)</title>
<description>
Aug 30-Sep 13, 2026 --
Iceland --
TF --
QSL: LoTW) --
Source: OPDX (Aug 30, 2026) --
By DA6IC as TF/DA6IC/p fm Iceland's Ring Road; focus on 40 15 10m; SSB, FT8 FT4 as needed due to propagation; 50-100w;POTA activations
</description>
<link>http://www.ng3k.com/Misc/adxo.html</link>
</item>

<item>
<title>San Andres: Oct 1-9, 2026 -- HK0 -- QSL via: Club Log</title>
<description>
Oct 1-9, 2026 --
San Andres I --
HK0 --
QSL: Club Log --
Source: DX-World (Sep 1, 2026) --
By PY8WW fm IOTA NA-033; 20-6m; SSB CW + digital; holiday style operation
</description>
<link>http://www.ng3k.com/Misc/adxo.html</link>
</item>

<item>
<title>Guyana: Dec 23, 2026-Jan 6, 2027 -- 8R1TM -- QSL via: PY1SAD</title>
<description>
Dec 23, 2026-Jan 6, 2027 --
Guyana --
8R1TM --
QSL: PY1SAD --
Source: DX-World (Nov 1, 2026) --
By PY1SAD fm Georgetown (GJ06vs); HF + 6m; CW SSB + digital; QSL via PY1SAD direct
</description>
<link>javascript:alert(1)</link>
</item>

</channel>
</rss>"#;

fn fixture() -> Vec<Dxped> {
    let e = parse(FIXTURE).expect("the fixture reads");
    assert_eq!(e.len(), 5);
    e
}

fn by_call<'a>(e: &'a [Dxped], call: &str) -> &'a Dxped {
    e.iter()
        .find(|d| d.call == call)
        .unwrap_or_else(|| panic!("no entry for {call}"))
}

fn ymd(unix: i64) -> String {
    let d = time::OffsetDateTime::from_unix_timestamp(unix).unwrap();
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        d.year(),
        d.month() as u8,
        d.day(),
        d.hour(),
        d.minute(),
        d.second()
    )
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn an_items_fields_are_read() {
    let e = fixture();
    let v = by_call(&e, "V51WH");
    assert_eq!(v.entity, "Namibia");
    assert_eq!(v.qsl, "DK2WH");
    assert_eq!(v.source, "MM0NDX (Jul 5, 2026)");
    assert_eq!(v.dates, "Aug 25-Oct 10, 2026");
    // (the text as written: the bands read from it lose its "incl 60m")
    assert_eq!(
        v.info,
        "By DK2WH fm nr Omaruru; 160-6m, incl 60m; QRV as V55Y in CQWW RTTY Contest"
    );
}

#[test]
fn every_shape_of_run_includes_its_last_day() {
    let e = fixture();
    for (call, start, end) in [
        ("V51WH", "2026-08-25T00:00:00", "2026-10-10T23:59:59"),
        ("P29YY", "2026-08-29T00:00:00", "2026-09-08T23:59:59"),
        ("8R1TM", "2026-12-23T00:00:00", "2027-01-06T23:59:59"),
    ] {
        let d = by_call(&e, call);
        assert_eq!(ymd(d.start_unix), start, "{call}");
        assert_eq!(ymd(d.end_unix), end, "{call}");
    }
}

#[test]
fn a_run_in_one_month_and_one_over_new_year_without_its_first_year() {
    let (s, e) = dates("Sep 1-12, 2026").unwrap();
    assert_eq!(&ymd(s)[..10], "2026-09-01");
    assert_eq!(&ymd(e)[..10], "2026-09-12");
    let (s, e) = dates("Dec 28-Jan 8, 2027").unwrap();
    assert_eq!(&ymd(s)[..10], "2026-12-28");
    assert!(e > s);
    assert_eq!(dates("not a date at all"), None);
    // (one day; a day past the month's end runs into the next, as the original's calendar does)
    let (s, e) = dates("Mar 3, 2027").unwrap();
    assert_eq!(
        (ymd(s), ymd(e)),
        ("2027-03-03T00:00:00".into(), "2027-03-03T23:59:59".into())
    );
    assert_eq!(&ymd(dates("Feb 30-31, 2027").unwrap().0)[..10], "2027-03-02");
}

#[test]
fn bands_from_runs_lists_and_hf() {
    let e = fixture();
    assert_eq!(
        by_call(&e, "V51WH").bands,
        strs(&[
            "160m", "80m", "60m", "40m", "30m", "20m", "17m", "15m", "12m", "10m", "6m"
        ])
    );
    // ("40 15 10m" shares one "m"; "50-100w" is power)
    assert_eq!(by_call(&e, "TF/DA6IC").bands, strs(&["40m", "15m", "10m"]));
    assert_eq!(
        by_call(&e, "8R1TM").bands,
        strs(&["160m", "80m", "40m", "30m", "20m", "17m", "15m", "12m", "10m", "6m"])
    );
    assert!(bands("By G0ABC fm somewhere; details to follow").is_empty());
}

#[test]
fn modes_in_capitals_so_fm_for_from_isnt_fm() {
    let e = fixture();
    for d in &e {
        assert!(!d.modes.contains(&"FM".to_string()), "{}: {:?}", d.call, d.modes);
    }
    assert_eq!(by_call(&e, "P29YY").modes, strs(&["CW", "SSB", "FT8"]));
    assert_eq!(by_call(&e, "TF/DA6IC").modes, strs(&["SSB", "FT8", "FT4"]));
    assert_eq!(by_call(&e, "8R1TM").modes, strs(&["CW", "SSB", "DIGITAL"]));
    assert_eq!(modes("By G0ABC fm home; 2m FM only"), strs(&["FM"]));
}

#[test]
fn a_grid_and_an_iota_reference() {
    let e = fixture();
    let p = by_call(&e, "P29YY");
    assert_eq!((p.grid.as_str(), p.iota.as_str()), ("QI57jk", "OC-008"));
    assert_eq!(GRID.find("By DK2WH fm nr Omaruru; worked AB12CD"), None);
}

#[test]
fn a_prefix_by_its_shape() {
    for c in [
        "TF", "J3", "9N", "HP", "HK0", "V4", "S79", "PJ2", "FO", "FS", "VP9", "JD1", "ZA", "J6",
    ] {
        assert!(prefix_only(c), "{c} read as a call");
    }
    for c in [
        "V51WH", "P29YY", "D44TWO", "8R1TM", "T88PB", "3W9C", "Z68PX", "S9R", "C8K", "C5H",
    ] {
        assert!(!prefix_only(c), "{c} read as a prefix");
    }
}

#[test]
fn a_prefix_whose_call_the_text_gives_is_that_call() {
    let e = fixture();
    let tf = by_call(&e, "TF/DA6IC");
    assert!(!tf.prefix_only);
    assert_eq!(tf.announced_as, "TF");
    assert_eq!(tf.operating_calls, strs(&["TF/DA6IC"]));
    assert!(tf.also_calls.is_empty());
    let v = by_call(&e, "V51WH");
    assert!(!v.prefix_only && v.announced_as.is_empty());
    let bare = by_call(&e, "HK0");
    assert!(bare.prefix_only && bare.announced_as.is_empty() && bare.operating_calls.is_empty());
}

#[test]
fn only_http_pages_and_not_the_feeds_own() {
    let e = fixture();
    assert_eq!(by_call(&e, "P29YY").website, "https://oh7o.com/p29yy/");
    assert_eq!(by_call(&e, "V51WH").website, "");
    assert_eq!(by_call(&e, "8R1TM").website, "");
    for bad in ["file:///etc/passwd", "data:text/html,x", "http://a b", ""] {
        assert_eq!(website(bad), "", "{bad}");
    }
}

#[test]
fn other_calls_mentioned() {
    let e = fixture();
    let v = by_call(&e, "V51WH");
    assert_eq!(v.also_calls, strs(&["V55Y"]));
    assert_eq!(v.call, "V51WH");
    assert!(by_call(&e, "TF/DA6IC").also_calls.is_empty());
    assert!(v.operating_calls.is_empty());
}

#[test]
fn the_calls_for_a_prefix() {
    for (prefix, info, want) in [
        (
            "PJ2",
            "By K5SL as PJ2/K5SL; 40-17m; CW; mornings and late afternoons",
            vec!["PJ2/K5SL"],
        ),
        (
            "S79",
            "By DL2SBY as S79/DL2SBY fm Mahe I (IOTA AF-024, LI75rk); 80-6m; CW SSB FT8; QSL via DL2SBY direct",
            vec!["S79/DL2SBY"],
        ),
        (
            "VP9",
            "By W9HT as W9HT/VP9; HF + 6m; CW SSB FT8; QSL via W9HT Direct",
            vec!["W9HT/VP9"],
        ),
        (
            "J3",
            "By MM8IJU as J38LD and GM5RDX as J38DX fm IOTA NA-024; 80-6m; SSB FT8 FT4",
            vec!["J38LD", "J38DX"],
        ),
        (
            "JD1",
            "By JA1XYZ as JD1BON, JD1BOK, JE1NVD/JD1 and JI1CRM/JD1; 160-6m",
            vec!["JD1BON", "JD1BOK", "JE1NVD/JD1", "JI1CRM/JD1"],
        ),
        (
            "HK0",
            "By PY8WW fm IOTA NA-033; 20-6m; SSB CW + digital; holiday style operation",
            vec![],
        ),
        ("FT", "By G0ABC; 20m; FT8 FT4; 100w", vec![]),
        ("FS", "By DL1MGB; FS is the entity; 160-10m; CW", vec![]),
    ] {
        assert_eq!(operating_calls(info, prefix), strs(&want), "{prefix}");
    }
}

#[test]
fn a_feed_that_doesnt_read_is_an_error() {
    let broken = "<rss version=\"2.0\"><channel><item><title>x</title><description>nothing useful</description><link>x</link></item></channel></rss>";
    assert!(parse(broken).is_err());
    assert!(parse("<rss version=\"2.0\"><channel></channel></rss>").is_err());
    assert!(parse("this is not xml").is_err());
}

#[test]
fn escapes_and_cdata_undone() {
    assert_eq!(
        text_of("A &amp; B &lt;x&gt; &#65;&#x42; &bogus; & c"),
        "A & B <x> AB &bogus; & c"
    );
    assert_eq!(text_of("<![CDATA[a & <b>]]>"), "a & <b>");
    let x = "<rss><channel><item><title>t</title><description><![CDATA[x]]></description><link>https://a.b/?x=1&amp;y=2</link></item></channel></rss>";
    assert_eq!(
        items(x).unwrap()[0],
        Item {
            title: "t".into(),
            description: "x".into(),
            link: "https://a.b/?x=1&y=2".into()
        }
    );
}

/// An HTTP server on a free port answering each request with `reply(its headers)`: (status, extra headers, body).
fn stub(reply: impl Fn(&str) -> (u16, String, String) + Send + Sync + 'static) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/adxo.xml", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { break };
            let mut head = String::new();
            let mut r = BufReader::new(s.try_clone().unwrap());
            loop {
                let mut line = String::new();
                if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                head.push_str(&line);
            }
            let (code, extra, body) = reply(&head.to_ascii_lowercase());
            let _ = write!(
                s,
                "HTTP/1.1 {code} X\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    url
}

#[test]
fn a_conditional_get_then_a_304_keeps_the_list_and_its_time() {
    let asked_again = Arc::new(AtomicBool::new(false));
    let a = asked_again.clone();
    let url = stub(move |h| {
        if h.contains("if-none-match: \"deadbeef\"") {
            a.store(true, Ordering::SeqCst);
            (304, String::new(), String::new())
        } else {
            (200, "ETag: \"deadbeef\"\r\n".into(), FIXTURE.into())
        }
    });
    let mut c = Calendar::default();
    assert_eq!(take(&mut c, fetch_once(&url, "", ""), 1_000), Ok(5));
    assert_eq!(c.etag, "\"deadbeef\"");
    let got = fetch_once(&url, &c.etag, &c.modified);
    assert_eq!(take(&mut c, got, 2_000), Ok(5));
    assert!(asked_again.load(Ordering::SeqCst));
    assert_eq!((c.entries.len(), c.loaded_ms, c.attempt_ms), (5, 1_000, 2_000));
    // (sorted: soonest first)
    let calls: Vec<_> = c.entries.iter().map(|d| d.call.as_str()).collect();
    assert_eq!(calls, ["V51WH", "P29YY", "TF/DA6IC", "HK0", "8R1TM"]);
}

#[tokio::test]
async fn a_dead_feed_is_tried_4_times_and_what_was_loaded_stays() {
    let up = Arc::new(AtomicBool::new(true));
    let hits = Arc::new(AtomicU32::new(0));
    let (u, h) = (up.clone(), hits.clone());
    let url = stub(move |_| {
        h.fetch_add(1, Ordering::SeqCst);
        if u.load(Ordering::SeqCst) {
            (200, String::new(), FIXTURE.into())
        } else {
            (500, String::new(), "down".into())
        }
    });
    let (_tx, mut rx) = tokio::sync::watch::channel(false);
    *CALENDAR.lock().unwrap() = Calendar::default();
    assert_eq!(refresh(&url, Duration::from_millis(1), &mut rx).await, Ok(5));
    up.store(false, Ordering::SeqCst);
    hits.store(0, Ordering::SeqCst);
    let e = refresh(&url, Duration::from_millis(1), &mut rx).await.unwrap_err();
    assert!(e.contains("4 attempts failed") && e.contains("HTTP 500"), "{e}");
    assert_eq!(hits.load(Ordering::SeqCst), 4);
    {
        let c = CALENDAR.lock().unwrap();
        assert_eq!(c.entries.len(), 5);
        assert_eq!(c.failures, 1);
        let v = answer(&c, &Ask::default(), station::now_ms()).unwrap();
        assert_eq!(v["loaded"], true);
        assert!(v["lastError"].as_str().unwrap().contains("HTTP 500"));
    }
    up.store(true, Ordering::SeqCst);
    assert_eq!(refresh(&url, Duration::from_millis(1), &mut rx).await, Ok(5));
    let c = CALENDAR.lock().unwrap();
    assert!(
        answer(&c, &Ask::default(), station::now_ms())
            .unwrap()
            .get("lastError")
            .is_none()
    );
}

#[test]
fn a_feed_that_no_longer_reads_keeps_what_was_loaded() {
    let mut c = Calendar::default();
    take(
        &mut c,
        Ok(Got::Feed {
            body: FIXTURE.into(),
            etag: "e".into(),
            modified: String::new(),
        }),
        1,
    )
    .unwrap();
    let r = take(
        &mut c,
        Ok(Got::Feed {
            body: "<html>moved</html>".into(),
            etag: "f".into(),
            modified: String::new(),
        }),
        2,
    );
    assert!(r.is_err());
    assert_eq!((c.entries.len(), c.etag.as_str(), c.failures), (5, "e", 1));
}

#[test]
fn the_list_asked_for() {
    let now = 1_800_000_000i64;
    let d = |call: &str, s: i64, e: i64| Dxped {
        call: call.into(),
        start_unix: now + s * 3600,
        end_unix: now + e * 3600,
        ..Default::default()
    };
    let c = Calendar {
        entries: vec![
            d("ON1NOW", -24, 24),
            d("SO2ON", 48, 96),
            d("FA3R", 60 * 24, 65 * 24),
            d("PA5ST", -96, -48),
        ],
        loaded_ms: now * 1000,
        ..Default::default()
    };
    let ask = |a: Option<&str>, days: Option<&str>, limit: Option<&str>| Ask {
        active: a.map(Into::into),
        days: days.map(Into::into),
        limit: limit.map(Into::into),
    };
    let calls = |v: serde_json::Value| -> Vec<String> {
        v["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["call"].as_str().unwrap().to_string())
            .collect()
    };
    let at = now * 1000;
    let all = answer(&c, &ask(None, None, None), at).unwrap();
    assert_eq!(all["count"], 4);
    assert_eq!(
        (all["loaded"].clone(), all["stale"].clone()),
        (true.into(), false.into())
    );
    assert_eq!(
        calls(answer(&c, &ask(Some("1"), None, None), at).unwrap()),
        strs(&["ON1NOW"])
    );
    assert_eq!(
        calls(answer(&c, &ask(None, Some("7"), None), at).unwrap()),
        strs(&["ON1NOW", "SO2ON"])
    );
    assert_eq!(
        calls(answer(&c, &ask(None, None, Some("2")), at).unwrap()),
        strs(&["ON1NOW", "SO2ON"])
    );
    for e in answer(&c, &ask(Some("1"), None, None), at).unwrap()["entries"]
        .as_array()
        .unwrap()
    {
        assert_eq!(e["active"], true);
    }
    assert!(answer(&c, &ask(None, Some("-1"), None), at).is_err());
    assert!(answer(&c, &ask(None, Some("soon"), None), at).is_err());
    assert!(answer(&c, &ask(None, None, Some("-3")), at).is_err());
    // (two days without reaching the feed: said to be old)
    assert_eq!(
        answer(&c, &ask(None, None, None), at + STALE_AFTER_MS + 1).unwrap()["stale"],
        true
    );
    // (nothing loaded: not "stale", just not loaded)
    let v = answer(&Calendar::default(), &ask(None, None, None), at).unwrap();
    assert_eq!(
        (v["loaded"].clone(), v["stale"].clone(), v["count"].clone()),
        (false.into(), false.into(), 0.into())
    );
}

