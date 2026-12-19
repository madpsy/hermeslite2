//! The skimmer's tests/test_wsprnet.cpp, ported: against a pretend wsprnet on this machine (the HTTP path) and in
//! virtual time (the POST hook): the multipart form curl -F makes; whole cycles up to 999 spots, sorted as sort -k
//! 1,1 -k 2,2 -k 6,6n; our own call dropped as grep -iw does; a reporter a directory; the reply read, and what each
//! reply (or none) does to the spool; spots given up on kept in rejected/, network errors waited on longer each
//! time, a server that hangs, resets or errs never losing a spot, the spool made again if it has gone.

use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

// ---- a pretend wsprnet

/// Each POST kept, each answered with the next of `replies` (the last again once they run out): a body, sent with
/// 200 OK; "@500 body" with that status; "@hang" never answered (held until the test ends); "" the connection closed
/// at once.
struct FakeWsprnet {
    port: u16,
    requests: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl FakeWsprnet {
    fn new(replies: &[&str]) -> FakeWsprnet {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let port = l.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(vec![]));
        let stop = Arc::new(AtomicBool::new(false));
        let replies: Vec<String> = replies.iter().map(|s| s.to_string()).collect();
        let (rq, st) = (requests.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            let mut held: Vec<TcpStream> = vec![];
            let mut next = 0usize;
            while !st.load(Ordering::SeqCst) {
                let Ok((mut c, _)) = l.accept() else {
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                };
                c.set_nonblocking(false).unwrap();
                c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut req: Vec<u8> = vec![];
                let mut want = usize::MAX;
                let mut b = [0u8; 8192];
                while let Ok(n) = c.read(&mut b) {
                    if n == 0 {
                        break;
                    }
                    req.extend_from_slice(&b[..n]);
                    let text = String::from_utf8_lossy(&req).to_string();
                    if want == usize::MAX
                        && let Some(head) = text.find("\r\n\r\n")
                    {
                        let cl = text[..head].lines().find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length").then(|| v.trim().parse::<usize>().ok()).flatten()
                        });
                        want = head + 4 + cl.unwrap_or(0);
                    }
                    if req.len() >= want {
                        break;
                    }
                }
                let reply = {
                    let mut r = rq.lock().unwrap();
                    r.push(String::from_utf8_lossy(&req).into_owned());
                    let x =
                        if replies.is_empty() { String::new() } else { replies[next.min(replies.len() - 1)].clone() };
                    next += 1;
                    x
                };
                if reply == "@hang" {
                    held.push(c);
                    continue;
                }
                if !reply.is_empty() {
                    let (status, body) = match reply.strip_prefix("@500 ") {
                        Some(b) => ("500 Internal Server Error", b.to_string()),
                        None => ("200 OK", reply),
                    };
                    let r = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = c.write_all(r.as_bytes());
                }
            }
        });
        FakeWsprnet { port, requests, stop, thread: Some(thread) }
    }
    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/meptspots.php", self.port)
    }
    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for FakeWsprnet {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn spot(time: &str, mhz: f64, call: &str) -> Spot {
    Spot {
        date: "261008".into(),
        time: time.into(),
        sync: 0.5,
        snr: -20,
        snr_db: -20.0,
        dt: 0.1,
        freq_mhz: mhz,
        call: call.into(),
        grid: "FN42".into(),
        dbm: 30,
        dbm_known: true,
        ..Default::default()
    }
}

static SPOOLS: AtomicUsize = AtomicUsize::new(0);

struct Spool {
    dir: PathBuf,
}

impl Spool {
    fn new() -> Spool {
        let dir = std::env::temp_dir().join(format!(
            "hl2trx_wsprnet_{}_{}",
            std::process::id(),
            SPOOLS.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        Spool { dir }
    }
    fn all(&self) -> Vec<PathBuf> {
        fn walk(d: &Path, out: &mut Vec<PathBuf>) {
            if let Ok(rd) = std::fs::read_dir(d) {
                for e in rd.flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        walk(&p, out);
                    } else {
                        out.push(p);
                    }
                }
            }
        }
        let mut out = vec![];
        walk(&self.dir, &mut out);
        out
    }
    fn in_rejected(p: &Path) -> bool {
        p.parent().and_then(|d| d.file_name()).is_some_and(|n| n == "rejected")
    }
    /// Spot files waiting, every reporter's.
    fn files(&self) -> usize {
        self.all().iter().filter(|p| file_name(p).contains("_spots.txt") && !Self::in_rejected(p)).count()
    }
    fn rejected(&self) -> usize {
        self.all().iter().filter(|p| Self::in_rejected(p)).count()
    }
}

impl Drop for Spool {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const CALL: &str = "M9PSY";
const GRID: &str = "IO86HA12"; // 8 characters: sent as 6

fn options(sp: &Spool, url: &str) -> Options {
    let mut o = Options::new("SK_test", sp.dir.clone());
    o.url = url.into();
    o.timeout_s = 2;
    o.clock = Some(Box::new(|| 1791462600.0)); // 2026-10-08 12:30 UTC: the test spots' cycles are 30 minutes old
    o
}

fn queue(up: &Uploader, band: &str, cycle: &str, spots: &[Spot]) -> bool {
    up.queue(CALL, GRID, band, cycle, spots)
}

/// A field of a multipart body.
fn field(req: &str, name: &str) -> String {
    let Some(at) = req.find(&format!("name=\"{name}\"")) else { return "<none>".into() };
    let start = req[at..].find("\r\n\r\n").unwrap() + at + 4;
    let end = req[start..].find("\r\n--").unwrap() + start;
    req[start..end].to_string()
}

const NOWHERE: &str = "http://127.0.0.1:9/meptspots.php";

#[test]
fn the_form_as_curl_sends_it() {
    let (body, ty) = Uploader::form("SK_3.1", "a\nb\n", "M9PSY", "IO86HA", "XYZ");
    assert_eq!(ty, "multipart/form-data; boundary=XYZ");
    assert_eq!(
        body,
        "--XYZ\r\nContent-Disposition: form-data; name=\"version\"\r\n\r\nSK_3.1\r\n\
         --XYZ\r\nContent-Disposition: form-data; name=\"allmept\"; filename=\"spots.txt\"\r\nContent-Type: text/plain\r\n\r\na\nb\n\r\n\
         --XYZ\r\nContent-Disposition: form-data; name=\"call\"\r\n\r\nM9PSY\r\n\
         --XYZ\r\nContent-Disposition: form-data; name=\"grid\"\r\n\r\nIO86HA\r\n\
         --XYZ--\r\n"
    );
}

#[test]
fn reporter_directories() {
    assert_eq!(Uploader::reporter_dir("M9PSY", "IO86HA"), "M9PSY_IO86HA");
    assert_eq!(Uploader::reporter_dir("PJ4/K1ABC", "FK52"), "PJ4=K1ABC_FK52");
    assert_eq!(Uploader::reporter_of("PJ4=K1ABC_FK52"), Some(("PJ4/K1ABC".into(), "FK52".into())));
    assert_eq!(Uploader::reporter_of("nounderscore"), None);
    assert_eq!(Uploader::reporter_of("_FK52"), None);
}

#[test]
fn replies_read() {
    assert_eq!(Uploader::counts("<html>\n3 out of 5 spot(s) added\n</html>"), Some((3, 5)));
    assert_eq!(Uploader::counts("0 out of 2 spot(s) added"), Some((0, 2)));
    assert_eq!(Uploader::counts("invalid grid"), None);
    assert_eq!(Uploader::counts(""), None);
    // Two lines say so: not one count.
    assert_eq!(Uploader::counts("1 out of 1 spot(s) added\n2 out of 2 spot(s) added"), None);
    // Counts that are not numbers: unreadable, not taken as sent.
    assert_eq!(Uploader::counts("some out of all spot(s) added"), None);
    assert_eq!(Uploader::counts("3 spot(s) added"), None);
}

#[test]
fn a_reply_as_it_is_shown() {
    assert_eq!(
        Uploader::said("<html><body>\n35 out of 35 spot(s) added<br>\n</body>\n</html>\n"),
        "35 out of 35 spot(s) added"
    );
    assert_eq!(
        Uploader::said("<p>Upload limit of 2000 spots per hour reached</p>\n</html>"),
        "Upload limit of 2000 spots per hour reached"
    );
    assert_eq!(Uploader::said("<html>\n<b>ERROR:</b>   invalid   grid\n</html>"), "ERROR: invalid grid");
    assert_eq!(Uploader::said("</html>"), "(nothing but markup)");
    assert_eq!(Uploader::said(""), "(nothing but markup)");
    assert_eq!(Uploader::said(&"x".repeat(400)), format!("{}...", "x".repeat(300)));
}

#[test]
fn our_own_call_as_grep_finds_it() {
    assert!(Uploader::has_word("261008 1200  0.50 -20  0.10   14.0970000 M9PSY          IO86   30  0    2", "m9psy"));
    assert!(Uploader::has_word("261008 1200  0.50 -20  0.10   14.0970000 M9PSY/P               30  0    2", "M9PSY"));
    assert!(!Uploader::has_word("261008 1200  0.50 -20  0.10   14.0970000 MM9PSY         IO86   30  0    2", "M9PSY"));
    assert!(!Uploader::has_word("261008 1200  0.50 -20  0.10   14.0970000 M9PSYA         IO86   30  0    2", "M9PSY"));
}

#[test]
fn an_upload_as_it_is_made() {
    let sp = Spool::new();
    let net = FakeWsprnet::new(&["3 out of 3 spot(s) added"]);
    let up = Uploader::new(options(&sp, &net.url()));
    assert!(queue(
        &up,
        "20_120",
        "261008_1200",
        &[spot("1200", 14.0971, "K1ABC"), spot("1200", 14.0969, "W1AW"), spot("1200", 14.0970, "M9PSY")]
    ));
    assert!(queue(&up, "40_120", "261008_1200", &[spot("1200", 7.0401, "G4ABC")]));
    assert!(queue(&up, "40_120", "261008_1158", &[spot("1158", 7.0400, "DL1XYZ")]));
    assert_eq!(sp.files(), 3);
    assert!(sp.dir.join("M9PSY_IO86HA12").exists());
    up.pass(true);
    let reqs = net.requests();
    assert_eq!(reqs.len(), 1);
    assert!(reqs[0].starts_with("POST /meptspots.php HTTP/1.1\r\n"), "{}", &reqs[0][..60.min(reqs[0].len())]);
    assert_eq!(field(&reqs[0], "version"), "SK_test");
    assert_eq!(field(&reqs[0], "call"), "M9PSY");
    assert_eq!(field(&reqs[0], "grid"), "IO86HA");
    // Sorted by date, time, frequency; our own call gone.
    assert_eq!(
        field(&reqs[0], "allmept"),
        "261008 1158  0.50 -20  0.10    7.0400000 DL1XYZ         FN42   30  0    2\n\
         261008 1200  0.50 -20  0.10    7.0401000 G4ABC          FN42   30  0    2\n\
         261008 1200  0.50 -20  0.10   14.0969000 W1AW           FN42   30  0    2\n\
         261008 1200  0.50 -20  0.10   14.0971000 K1ABC          FN42   30  0    2\n"
    );
    assert_eq!(sp.files(), 0);
    let st = up.status();
    assert_eq!((st.uploads, st.spots_offered, st.spots_added), (1, 4, 3));
    assert_eq!(st.last_reply, "3 out of 3 spot(s) added");
    assert!(st.last_error.is_empty());
}

#[test]
fn the_test_datas_spots_end_to_end() {
    // The skimmer's tests/data/wspr/ALL_WSPR.TXT's 261008 lines, as wsprd writes them, one a call, less our own
    // call: what wsprnet gets, sorted as sort does.
    let all = "\
261008 1200  -3  0.20  14.0971310  W1AW FN31 37           0  0.75  1  1    0  0   0     1 33931
261008 1200 -18 -0.20  14.0970330  <PJ4/K1ABC> FK52UD 37  0  0.41  1  1    0  0   0     1 33931
261008 1200 -12  1.50  14.0970770  K1ABC/P 23           2  0.52  1  1    0  0   0     1 33931
261008 1200 -29 -1.20  14.0970990  QQ1QQQ AA00 0           0  0.11  1  1    0  0   0     1 33931
261008 1200 -25  0.20  14.0971310  W1AW FN31 37           0  0.70  1  1    0  0   0     1 33931
261008 1200 -20  0.20  14.0971000  <...> FN31 37           0  0.70  1  1    0  0   0     1 33931
";
    let sp = Spool::new();
    let net = FakeWsprnet::new(&["4 out of 4 spot(s) added"]);
    let up = Uploader::new(options(&sp, &net.url()));
    let spots: Vec<Spot> = all.lines().filter_map(super::super::wspr::parse_all_wspr).collect();
    assert_eq!(spots.len(), 5);
    assert!(queue(&up, "20_120", "261008_1200", &super::super::wspr::best_per_call(&spots)));
    up.pass(true);
    assert_eq!(net.requests().len(), 1);
    assert_eq!(
        field(&net.requests()[0], "allmept"),
        "261008 1200  0.41 -18 -0.20   14.0970330 PJ4/K1ABC      FK52UD 37  0    2\n\
         261008 1200  0.52 -12  1.50   14.0970770 K1ABC/P               23  2    2\n\
         261008 1200  0.11 -29 -1.20   14.0970990 QQ1QQQ         AA00    0  0    2\n\
         261008 1200  0.75  -3  0.20   14.0971310 W1AW           FN31   37  0    2\n"
    );
}

/// The POST hook in place of HTTP: each answered with the next of `replies`, the bodies kept.
fn hooked(o: &mut Options, replies: &[&str]) -> Arc<Mutex<Vec<String>>> {
    let bodies = Arc::new(Mutex::new(vec![]));
    let replies: Vec<String> = replies.iter().map(|s| s.to_string()).collect();
    let b = bodies.clone();
    o.post = Some(Box::new(move |body, _, _| {
        let mut b = b.lock().unwrap();
        b.push(body.to_string());
        let r = replies[(b.len() - 1).min(replies.len() - 1)].clone();
        match r.strip_prefix("@500 ") {
            Some(x) => Ok(Reply { status: 500, body: x.into() }),
            None if r.is_empty() => Err("connection closed".into()),
            None => Ok(Reply { status: 200, body: r }),
        }
    }));
    bodies
}

#[test]
fn the_newest_spots_first_up_to_the_upload_size() {
    let sp = Spool::new();
    let mut o = options(&sp, NOWHERE);
    let net = hooked(&mut o, &["1 out of 1 spot(s) added"]);
    o.max_spots = 5;
    o.min_spots = 1;
    let up = Uploader::new(o);
    queue(
        &up,
        "20_120",
        "261008_1200",
        &[spot("1200", 14.0971, "A1A"), spot("1200", 14.0972, "B1B"), spot("1200", 14.0973, "C1C")],
    );
    queue(&up, "40_120", "261008_1200", &[spot("1200", 7.0401, "D1D")]);
    queue(&up, "20_120", "261008_1202", &[spot("1202", 14.0971, "E1E"), spot("1202", 14.0972, "F1F")]);
    up.pass(true);
    let reqs = net.lock().unwrap().clone();
    assert_eq!(reqs.len(), 1);
    // 6 waiting, 5 a time: the newest 5, as sorted; the oldest (D1D, 1200 on 7 MHz) waits, in its file.
    assert_eq!(
        field(&reqs[0], "allmept"),
        "261008 1200  0.50 -20  0.10   14.0971000 A1A            FN42   30  0    2\n\
         261008 1200  0.50 -20  0.10   14.0972000 B1B            FN42   30  0    2\n\
         261008 1200  0.50 -20  0.10   14.0973000 C1C            FN42   30  0    2\n\
         261008 1202  0.50 -20  0.10   14.0971000 E1E            FN42   30  0    2\n\
         261008 1202  0.50 -20  0.10   14.0972000 F1F            FN42   30  0    2\n"
    );
    assert_eq!(sp.files(), 1);
    up.pass(true);
    assert!(field(&net.lock().unwrap()[1], "allmept").contains("D1D"));
    assert_eq!(sp.files(), 0);
    // A cycle over the upload size: sent in parts, its newest spots first, the rest kept in its file.
    let many: Vec<Spot> = (0..7).map(|i| spot("1204", 14.0971 + i as f64 * 1e-5, &format!("K{i}AA"))).collect();
    queue(&up, "20_120", "261008_1204", &many);
    up.pass(true);
    let r = net.lock().unwrap()[2].clone();
    assert!(!field(&r, "allmept").contains("K0AA"));
    assert!(field(&r, "allmept").contains("K6AA"));
    assert_eq!(sp.files(), 1);
    up.pass(true);
    let r = net.lock().unwrap()[3].clone();
    assert!(field(&r, "allmept").contains("K0AA"));
    assert!(field(&r, "allmept").contains("K1AA"));
    assert_eq!(sp.files(), 0);
}

#[test]
fn each_reporters_spots_in_uploads_of_their_own() {
    let sp = Spool::new();
    let mut o = options(&sp, NOWHERE);
    let net = hooked(&mut o, &["1 out of 1 spot(s) added"]);
    let up = Uploader::new(o);
    up.queue("PJ4/K1ABC", "FK52", "20_120", "261008_1200", &[spot("1200", 14.0971, "A1A")]);
    queue(&up, "20_120", "261008_1202", &[spot("1202", 14.0971, "B1B")]);
    up.pass(true);
    let reqs = net.lock().unwrap().clone();
    assert_eq!(reqs.len(), 2);
    let mut who: Vec<String> = reqs.iter().map(|r| format!("{} {}", field(r, "call"), field(r, "grid"))).collect();
    who.sort();
    assert_eq!(who, ["M9PSY IO86HA", "PJ4/K1ABC FK52"]);
    assert_eq!(sp.files(), 0);
}

#[test]
fn what_each_reply_does_to_the_spool() {
    // Some added: sent, not offered again.
    {
        let sp = Spool::new();
        let mut o = options(&sp, NOWHERE);
        hooked(&mut o, &["2 out of 3 spot(s) added"]);
        let up = Uploader::new(o);
        queue(
            &up,
            "20_120",
            "261008_1200",
            &[spot("1200", 14.0971, "A1A"), spot("1200", 14.0972, "B1B"), spot("1200", 14.0973, "C1C")],
        );
        up.pass(true);
        assert_eq!(sp.files(), 0);
        assert_eq!(up.status().spots_added, 2);
    }
    // 0 added: not offered again.
    {
        let sp = Spool::new();
        let mut o = options(&sp, NOWHERE);
        hooked(&mut o, &["0 out of 1 spot(s) added"]);
        let up = Uploader::new(o);
        queue(&up, "20_120", "261008_1200", &[spot("1200", 14.0971, "A1A")]);
        up.pass(true);
        assert_eq!((sp.files(), sp.rejected()), (0, 0));
    }
    // An upload limit: kept in rejected/, not offered again (refused is told by on_upload alone).
    {
        let sp = Spool::new();
        let mut o = options(&sp, NOWHERE);
        hooked(&mut o, &["<p>Upload limit of 2000 spots per hour reached</p>"]);
        let given_up = Arc::new(AtomicUsize::new(0));
        let g = given_up.clone();
        o.on_given_up = Some(Box::new(move |n| {
            g.fetch_add(n, Ordering::SeqCst);
        }));
        let up = Uploader::new(o);
        queue(&up, "20_120", "261008_1200", &[spot("1200", 14.0971, "A1A")]);
        up.pass(true);
        assert_eq!((sp.files(), sp.rejected()), (0, 1));
        assert_eq!(up.status().spots_rejected, 1);
        assert_eq!(given_up.load(Ordering::SeqCst), 0);
    }
    // An upload limit after N of M: the first M sent done, the rest offered again.
    {
        let sp = Spool::new();
        let mut o = options(&sp, NOWHERE);
        let net = hooked(
            &mut o,
            &[
                "<p>Upload limit of 1000 spots or 100 dupes reached.</p> 1 out of 3 spot(s) added",
                "2 out of 2 spot(s) added",
            ],
        );
        let told = Arc::new(Mutex::new(vec![]));
        let t = told.clone();
        o.on_upload = Some(Box::new(move |r| t.lock().unwrap().push(r)));
        let up = Uploader::new(o);
        queue(&up, "20_120", "261008_1200", &[spot("1200", 14.0971, "A1A"), spot("1200", 14.0973, "C1C")]);
        queue(&up, "40_120", "261008_1200", &[spot("1200", 7.0401, "D1D")]);
        queue(&up, "20_120", "261008_1202", &[spot("1202", 14.0971, "E1E"), spot("1202", 14.0972, "F1F")]);
        up.pass(true);
        // Sent in order D1D A1A C1C E1E F1F: the first 3 done.
        assert_eq!((sp.files(), sp.rejected()), (1, 0));
        assert_eq!((up.status().spots_added, up.status().spots_rejected), (1, 0));
        {
            let told = told.lock().unwrap();
            assert_eq!(told.len(), 1);
            assert_eq!(
                (told[0].outcome.as_str(), told[0].offered, told[0].added, told[0].lines.len()),
                ("added", 3, 1, 3)
            );
        }
        up.pass(true);
        let again = field(&net.lock().unwrap()[1], "allmept");
        assert!(again.contains("E1E") && again.contains("F1F") && !again.contains("C1C"));
        assert_eq!(sp.files(), 0);
        assert_eq!(up.status().spots_added, 3);
    }
    // An upload limit, all M of M sent: done.
    {
        let sp = Spool::new();
        let mut o = options(&sp, NOWHERE);
        hooked(&mut o, &["Upload limit of 1000 spots or 100 dupes reached. 0 out of 1 spot(s) added"]);
        let up = Uploader::new(o);
        queue(&up, "20_120", "261008_1200", &[spot("1200", 14.0971, "A1A")]);
        up.pass(true);
        assert_eq!((sp.files(), sp.rejected()), (0, 0));
    }
    // An unreadable reply: offered again, 10 times, then kept in rejected/ (the count kept across a restart).
    {
        let sp = Spool::new();
        let given_up = Arc::new(AtomicUsize::new(0));
        let make = |sp: &Spool| {
            let mut o = options(sp, NOWHERE);
            let net = hooked(&mut o, &["ERROR: invalid grid"]);
            let g = given_up.clone();
            o.on_given_up = Some(Box::new(move |n| {
                g.fetch_add(n, Ordering::SeqCst);
            }));
            (Uploader::new(o), net)
        };
        let (up, net1) = make(&sp);
        queue(&up, "20_120", "261008_1200", &[spot("1200", 14.0971, "A1A")]);
        for _ in 1..10 {
            up.pass(true);
            assert_eq!(sp.files(), 1);
        }
        assert_eq!(given_up.load(Ordering::SeqCst), 0);
        let (again, net2) = make(&sp);
        again.pass(true);
        assert_eq!((sp.files(), sp.rejected()), (0, 1));
        assert_eq!(given_up.load(Ordering::SeqCst), 1);
        assert_eq!(net1.lock().unwrap().len() + net2.lock().unwrap().len(), 10);
    }
    // A server error: as no reply, offered again.
    {
        let sp = Spool::new();
        let mut o = options(&sp, NOWHERE);
        hooked(&mut o, &["@500 <html>Internal Server Error</html>", "1 out of 1 spot(s) added"]);
        let up = Uploader::new(o);
        queue(&up, "20_120", "261008_1200", &[spot("1200", 14.0971, "A1A")]);
        up.pass(true);
        assert_eq!(sp.files(), 1);
        assert_eq!(up.status().last_error, "no reply: HTTP 500: Internal Server Error");
        assert_eq!(up.status().network_errors, 1);
        up.pass(true);
        assert_eq!(sp.files(), 0);
        assert!(up.status().last_error.is_empty());
    }
    // A reply with nothing in it: as no reply, offered again.
    {
        let sp = Spool::new();
        let mut o = options(&sp, NOWHERE);
        hooked(&mut o, &["<html>\n</html>", "1 out of 1 spot(s) added"]);
        let up = Uploader::new(o);
        queue(&up, "20_120", "261008_1200", &[spot("1200", 14.0971, "A1A")]);
        up.pass(true);
        assert_eq!(sp.files(), 1);
        assert_eq!(up.status().last_error, "no reply: a reply with nothing in it");
        up.pass(true);
        assert_eq!(sp.files(), 0);
    }
}

#[test]
fn a_server_error_over_http_is_no_reply() {
    let sp = Spool::new();
    let net = FakeWsprnet::new(&["@500 <html>Internal Server Error</html>", "1 out of 1 spot(s) added"]);
    let up = Uploader::new(options(&sp, &net.url()));
    queue(&up, "20_120", "261008_1200", &[spot("1200", 14.0971, "A1A")]);
    up.pass(true);
    assert_eq!(sp.files(), 1);
    assert_eq!(up.status().last_error, "no reply: HTTP 500: Internal Server Error");
    up.pass(true);
    assert_eq!(sp.files(), 0);
}

#[test]
fn no_reply_never_loses_a_spot() {
    // Nothing listening.
    {
        let sp = Spool::new();
        let up = Uploader::new(options(&sp, NOWHERE));
        queue(&up, "20_120", "261008_1200", &[spot("1200", 14.0971, "A1A")]);
        up.pass(true);
        assert_eq!(sp.files(), 1);
        assert_eq!(up.status().network_errors, 1);
        assert!(up.status().last_error.starts_with("no reply"));
        up.pass(false); // within the wait: not tried
        assert_eq!(up.status().network_errors, 1);
    }
    // The connection closed with no answer.
    {
        let sp = Spool::new();
        let net = FakeWsprnet::new(&["", "1 out of 1 spot(s) added"]);
        let up = Uploader::new(options(&sp, &net.url()));
        queue(&up, "20_120", "261008_1200", &[spot("1200", 14.0971, "A1A")]);
        up.pass(true);
        assert_eq!(sp.files(), 1);
        up.pass(true);
        assert_eq!(sp.files(), 0);
        assert_eq!(net.requests().len(), 2);
    }
    // A server that never answers: timed out, kept.
    {
        let sp = Spool::new();
        let net = FakeWsprnet::new(&["@hang", "1 out of 1 spot(s) added"]);
        let up = Uploader::new(options(&sp, &net.url())); // a 2 s timeout
        queue(&up, "20_120", "261008_1200", &[spot("1200", 14.0971, "A1A")]);
        let t0 = std::time::Instant::now();
        up.pass(true);
        assert!(t0.elapsed() < Duration::from_secs(10));
        assert_eq!(sp.files(), 1);
        assert_eq!(up.status().network_errors, 1);
        up.pass(true);
        assert_eq!(sp.files(), 0);
    }
}

#[test]
fn no_reply_waited_on_longer_each_time() {
    let sp = Spool::new();
    let mut o = options(&sp, NOWHERE);
    let said = Arc::new(Mutex::new(vec![]));
    let s = said.clone();
    o.log = Some(Box::new(move |m| s.lock().unwrap().push(m)));
    let up = Uploader::new(o);
    queue(&up, "20_120", "261008_1200", &[spot("1200", 14.0971, "A1A")]);
    for _ in 0..7 {
        up.pass(true);
    }
    let waits: Vec<String> =
        said.lock().unwrap().iter().map(|m| m[m.rfind("again in ").unwrap()..].to_string()).collect();
    assert_eq!(
        waits,
        [
            "again in 10 s",
            "again in 20 s",
            "again in 40 s",
            "again in 60 s",
            "again in 60 s",
            "again in 60 s",
            "again in 60 s"
        ]
    );
    assert_eq!(sp.files(), 1);
}

#[test]
fn only_our_own_call_nothing_sent_the_files_gone() {
    let sp = Spool::new();
    let mut o = options(&sp, NOWHERE);
    let net = hooked(&mut o, &["1 out of 1 spot(s) added"]);
    let up = Uploader::new(o);
    queue(&up, "20_120", "261008_1200", &[spot("1200", 14.0971, "M9PSY")]);
    up.pass(true);
    assert!(net.lock().unwrap().is_empty());
    assert_eq!(sp.files(), 0);
}

#[test]
fn a_cycle_with_nothing_heard_flushed_nothing_sent() {
    let sp = Spool::new();
    let mut o = options(&sp, NOWHERE);
    let net = hooked(&mut o, &["1 out of 1 spot(s) added"]);
    let up = Uploader::new(o);
    queue(&up, "20_120", "261008_1200", &[]);
    assert_eq!(sp.files(), 1);
    up.pass(true);
    assert!(net.lock().unwrap().is_empty());
    assert_eq!(sp.files(), 0);
}

#[test]
fn waits_for_the_cycles_being_gathered_and_for_the_spool_to_settle() {
    let sp = Spool::new();
    let mut o = options(&sp, NOWHERE);
    let net = hooked(&mut o, &["1 out of 1 spot(s) added"]);
    let busy = Arc::new(AtomicUsize::new(1));
    let b = busy.clone();
    o.decoders_busy = Some(Box::new(move || b.load(Ordering::SeqCst)));
    let up = Uploader::new(o);
    queue(&up, "20_120", "261008_1200", &[spot("1200", 14.0971, "A1A")]);
    up.pass(false); // first look: not settled
    up.pass(false); // settled, but a cycle is being gathered
    assert!(net.lock().unwrap().is_empty());
    busy.store(0, Ordering::SeqCst);
    up.pass(false);
    assert_eq!(net.lock().unwrap().len(), 1);
    // More than 15 files: sent whether or not cycles are being gathered.
    busy.store(1, Ordering::SeqCst);
    for i in 0..16 {
        queue(&up, &i.to_string(), "261008_1202", &[spot("1202", 14.0971, "B1B")]);
    }
    up.pass(false);
    assert_eq!(net.lock().unwrap().len(), 2);
}

#[test]
fn what_waits_survives_a_restart_and_a_spool_cleared() {
    let sp = Spool::new();
    {
        let up = Uploader::new(options(&sp, NOWHERE));
        queue(&up, "20_120", "261008_1200", &[spot("1200", 14.0971, "A1A")]);
        up.pass(true);
    }
    assert_eq!(sp.files(), 1);
    let mut o = options(&sp, NOWHERE);
    let net = hooked(&mut o, &["1 out of 1 spot(s) added"]);
    let up = Uploader::new(o);
    up.pass(true);
    assert_eq!(net.lock().unwrap().len(), 1);
    assert_eq!(sp.files(), 0);
    // The spool cleared under us: made again, nothing lost after.
    std::fs::remove_dir_all(&sp.dir).unwrap();
    assert!(queue(&up, "20_120", "261008_1202", &[spot("1202", 14.0971, "B1B")]));
    assert_eq!(sp.files(), 1);
    up.pass(true);
    assert_eq!(sp.files(), 0);
}

#[test]
fn each_upload_told_as_it_went() {
    let sp = Spool::new();
    let mut o = options(&sp, NOWHERE);
    hooked(&mut o, &["2 out of 2 spot(s) added", "ERROR: invalid grid", "<p>Upload limit reached</p>"]);
    let told = Arc::new(Mutex::new(vec![]));
    let t = told.clone();
    o.on_upload = Some(Box::new(move |r| t.lock().unwrap().push(r)));
    let up = Uploader::new(o);
    queue(&up, "20_120", "261008_1200", &[spot("1200", 14.0971, "A1A"), spot("1200", 14.0972, "B1B")]);
    up.pass(true);
    queue(&up, "20_120", "261008_1202", &[spot("1202", 14.0971, "C1C")]);
    up.pass(true); // unreadable
    up.pass(true); // refused
    {
        let told = told.lock().unwrap();
        assert_eq!(told.len(), 3);
        assert_eq!((told[0].outcome.as_str(), told[0].offered, told[0].added), ("added", 2, 2));
        assert_eq!(
            (told[0].call.as_str(), told[0].grid.as_str(), told[0].reply.as_str()),
            ("M9PSY", "IO86HA", "2 out of 2 spot(s) added")
        );
        assert_eq!(told[0].lines.len(), 2);
        assert!(told[0].lines[0].contains("A1A"));
        assert_eq!(told[1].outcome, "unreadable");
        assert_eq!((told[2].outcome.as_str(), told[2].reply.as_str()), ("refused", "Upload limit reached"));
    }
    let mut o2 = options(&sp, NOWHERE);
    let t = told.clone();
    o2.on_upload = Some(Box::new(move |r| t.lock().unwrap().push(r)));
    let up2 = Uploader::new(o2);
    up2.queue(CALL, GRID, "20_120", "261008_1204", &[spot("1204", 14.0971, "D1D")]);
    up2.pass(true);
    assert_eq!(told.lock().unwrap().len(), 4);
    assert_eq!(told.lock().unwrap()[3].outcome, "no reply");
}

#[test]
fn an_upload_limit_with_no_counts_gives_up_the_spots_sent_alone() {
    let sp = Spool::new();
    let mut o = options(&sp, NOWHERE);
    hooked(&mut o, &["<p>Upload limit of 2000 spots per hour reached</p>"]);
    o.max_spots = 2;
    o.min_spots = 1;
    let up = Uploader::new(o);
    queue(
        &up,
        "20_120",
        "261008_1200",
        &[spot("1200", 14.0971, "A1A"), spot("1200", 14.0972, "B1B"), spot("1200", 14.0973, "C1C")],
    );
    up.pass(true);
    assert_eq!((sp.files(), sp.rejected()), (1, 1));
    assert_eq!(up.status().spots_rejected, 2);
    let rest = std::fs::read_to_string(sp.dir.join("M9PSY_IO86HA12").join("261008_1200_20_120_spots.txt")).unwrap();
    assert_eq!(rest, "261008 1200  0.50 -20  0.10   14.0971000 A1A            FN42   30  0    2\n");
}

// ---- a wsprnet in virtual time, for the upload size and the backlog

/// It looks at each spot sent in turn, spot_s seconds each after `overhead` a request: a spot it has (by date, time
/// and call) a dupe, 100 dupes "Upload limit ... reached. N out of M spot(s) added"; what it has looked at when the
/// timeout comes stays taken (or, with `finish_after_timeout`, all of it; with `keep_on_timeout` false, none), and
/// the client gets no reply. Its `state` at a time: up, refusing connections, taking them but answering with
/// nothing, a 502, or a reset after a while.
#[derive(Clone, Copy, PartialEq)]
enum Net {
    Up,
    Refused,
    EmptyReply,
    BadGateway,
    LateReset,
}

struct Sim {
    t: f64,
    spot_s: f64,
    overhead: f64,
    finish_after_timeout: bool,
    keep_on_timeout: bool,
    gateway_s: f64,
    reset_s: f64,
    state: Box<dyn FnMut(f64) -> Net + Send>,
    stored: BTreeMap<String, f64>,
    posts: usize,
    timeouts: usize,
    dupes_sent: usize,
    empty: usize,
    unanswered: usize,
}

impl Sim {
    fn new() -> Sim {
        Sim {
            t: 1791462600.0,
            spot_s: 0.8,
            overhead: 5.0,
            finish_after_timeout: false,
            keep_on_timeout: true,
            gateway_s: 1.0,
            reset_s: 80.0,
            state: Box::new(|_| Net::Up),
            stored: BTreeMap::new(),
            posts: 0,
            timeouts: 0,
            dupes_sent: 0,
            empty: 0,
            unanswered: 0,
        }
    }

    fn key(line: &str) -> String {
        let w = words(line);
        format!("{} {} {}", w[0], w[1], w[6])
    }

    fn post(&mut self, body: &str, timeout_ms: u64) -> Result<Reply, String> {
        self.posts += 1;
        let timeout = timeout_ms as f64 / 1000.0;
        let st = (self.state)(self.t);
        match st {
            Net::Refused => {
                self.t += 0.2;
                return Err("connection refused".into());
            }
            Net::BadGateway => {
                self.t += self.gateway_s;
                return Ok(Reply { status: 502, body: "<html><body><h1>502 Bad Gateway</h1></body></html>".into() });
            }
            Net::LateReset => {
                self.t += self.reset_s;
                return Err("connection reset".into());
            }
            _ => {}
        }
        let mept = field(body, "allmept");
        let sent = mept.matches('\n').count();
        let mut used = self.overhead;
        let (mut looked, mut added, mut dupes) = (0usize, 0usize, 0usize);
        let (mut limit, mut timed_out) = (false, false);
        let mut took = vec![];
        for l in mept.split('\n') {
            if l.is_empty() {
                continue;
            }
            if used + self.spot_s > timeout {
                timed_out = true;
                if !self.finish_after_timeout {
                    break;
                }
            }
            used += self.spot_s;
            looked += 1;
            let k = Self::key(l);
            if self.stored.contains_key(&k) {
                self.dupes_sent += 1;
                dupes += 1;
                if dupes >= 100 {
                    limit = true;
                    break;
                }
            } else {
                self.stored.insert(k.clone(), self.t + used);
                took.push(k);
                added += 1;
            }
        }
        if timed_out {
            self.t += timeout;
            self.timeouts += 1;
            self.unanswered += sent;
            if !self.keep_on_timeout {
                for k in &took {
                    self.stored.remove(k);
                }
            }
            return Err("timed out reading response".into());
        }
        self.t += used;
        if st == Net::EmptyReply {
            self.empty += 1;
            self.unanswered += sent;
            return Ok(Reply { status: 200, body: "<html>\n</html>\n".into() });
        }
        let n = format!("{added} out of {looked} spot(s) added");
        if limit {
            return Ok(Reply {
                status: 200,
                body: format!("<p>Upload limit of 1000 spots or 100 dupes reached. {n}</p>"),
            });
        }
        Ok(Reply {
            status: 200,
            body: format!("<html>Processing Log Upload<br>\n{n}<br>\nProcessing took 1 milliseconds.</html>"),
        })
    }
}

fn sim_opts(net: &Arc<Mutex<Sim>>, sp: &Spool) -> Options {
    let mut o = Options::new("SK_test", sp.dir.clone());
    let (a, b) = (net.clone(), net.clone());
    o.clock = Some(Box::new(move || a.lock().unwrap().t));
    o.post = Some(Box::new(move |body, _, ms| b.lock().unwrap().post(body, ms)));
    o
}

fn t_of(net: &Arc<Mutex<Sim>>) -> f64 {
    net.lock().unwrap().t
}

fn stamp(t: f64) -> (String, String) {
    let n = super::super::wspr::period_name(t as i64 * 1000);
    (n[..6].to_string(), n[7..].to_string())
}

/// The station: `bands` files a cycle, `per_band` spots each (every call new), queued as each 2-minute cycle ends;
/// the uploader looked at every 10 s, as its thread does. What was queued when, by key.
struct Station<'a> {
    net: Arc<Mutex<Sim>>,
    sp: &'a Spool,
    up: Uploader,
    bands: usize,
    per_band: usize,
    next_cycle: f64,
    queued: BTreeMap<String, f64>,
    serial: usize,
}

impl<'a> Station<'a> {
    fn new(net: &Arc<Mutex<Sim>>, sp: &'a Spool, tweak: impl FnOnce(&mut Options)) -> Station<'a> {
        let mut o = sim_opts(net, sp);
        tweak(&mut o);
        let t = t_of(net);
        Station {
            net: net.clone(),
            sp,
            up: Uploader::new(o),
            bands: 4,
            per_band: 15,
            next_cycle: (t / 120.0).floor() * 120.0 + 120.0,
            queued: BTreeMap::new(),
            serial: 0,
        }
    }

    /// Until virtual time `until`; `each` after every look.
    fn run(&mut self, until: f64, mut each: impl FnMut(&Station)) {
        while t_of(&self.net) < until {
            while self.next_cycle <= t_of(&self.net) {
                let cycle = self.next_cycle - 120.0; // the one just ended
                let (date, hhmm) = stamp(cycle);
                for b in 0..self.bands {
                    let mut spots = vec![];
                    for i in 0..self.per_band {
                        self.serial += 1;
                        let call = format!("K{}Z", self.serial);
                        let mut s = spot(&hhmm, 14.0970 + b as f64 + i as f64 * 1e-5, &call);
                        s.date = date.clone();
                        spots.push(s);
                        self.queued.insert(format!("{date} {hhmm} {call}"), self.next_cycle);
                    }
                    // and our own call now and then: never sent
                    if b == 0 && self.serial % 7 == 0 {
                        spots.push(spot(&hhmm, 14.0969, "M9PSY"));
                    }
                    assert!(self.up.queue("M9PSY", "IO86HA", &format!("{b}_120"), &format!("{date}_{hhmm}"), &spots));
                }
                self.next_cycle += 120.0;
            }
            self.up.pass(false);
            each(self);
            self.net.lock().unwrap().t += 10.0;
        }
    }

    /// The keys in the spool's files, or in rejected/'s.
    fn keys(&self, rejected: bool) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for p in self.sp.all() {
            if !file_name(&p).contains("_spots.txt") || Spool::in_rejected(&p) != rejected {
                continue;
            }
            for l in lines_of(&p) {
                out.insert(Sim::key(&l));
            }
        }
        out
    }

    /// Every spot queued is on wsprnet, waiting, or in rejected/; none of ours sent; in two of them no more than the
    /// spots sent with no answer. [stored, waiting, rejected, in two].
    fn account(&self) -> [usize; 4] {
        let (waiting, rejected) = (self.keys(false), self.keys(true));
        let net = self.net.lock().unwrap();
        let mut n = [0usize; 4];
        for k in self.queued.keys() {
            let (s, w, r) = (net.stored.contains_key(k), waiting.contains(k), rejected.contains(k));
            assert!(s || w || r, "{k} lost");
            n[0] += s as usize;
            n[1] += w as usize;
            n[2] += r as usize;
            n[3] += ((s as usize + w as usize + r as usize) > 1) as usize;
        }
        assert!(n[3] <= net.unanswered);
        assert!(net.stored.keys().all(|k| !k.contains("M9PSY")));
        n
    }
}

/// A scenario's figures, printed with WSPRNET_SIM=1 in the environment (as the skimmer's tests print theirs).
fn figures(m: &str) {
    if std::env::var_os("WSPRNET_SIM").is_some() {
        eprintln!("{m}");
    }
}

#[test]
fn the_upload_size_follows_wsprnet() {
    let sp = Spool::new();
    let net = Arc::new(Mutex::new(Sim::new()));
    net.lock().unwrap().keep_on_timeout = false; // no dupes here: the sizes alone
    let up = Uploader::new(sim_opts(&net, &sp));
    let many: Vec<Spot> = (0..2000).map(|i| spot("1200", 14.0970 + i as f64 * 1e-6, &format!("K{i}Z"))).collect();
    up.queue("M9PSY", "IO86HA", "20_120", "261008_1200", &many);
    assert_eq!(up.status().upload_size, 999);
    // 999 at 0.8 s a spot: past the 300 s timeout. Halved; 499 too.
    up.pass(true);
    assert_eq!(net.lock().unwrap().timeouts, 1);
    assert_eq!(up.status().upload_size, 499);
    up.pass(true);
    assert_eq!(net.lock().unwrap().timeouts, 2);
    assert_eq!(up.status().upload_size, 249);
    // 249 takes 204 s, over half the timeout: cut to what takes 40% of it, 249 x 120 / 204.2 = 146.
    up.pass(true);
    assert_eq!(net.lock().unwrap().timeouts, 2);
    assert_eq!(up.status().upload_size, 146);
    // 146 in 121.8 s: kept.
    up.pass(true);
    assert_eq!(up.status().upload_size, 146);
    // wsprnet quick again: a full upload in under 75 s doubles it, to 999.
    net.lock().unwrap().spot_s = 0.01;
    for want in [292, 584, 999, 999] {
        up.pass(true);
        assert_eq!(up.status().upload_size, want);
    }
    // A quick 502: says nothing of size, nothing changed; kept.
    net.lock().unwrap().state = Box::new(|_| Net::BadGateway);
    up.queue("M9PSY", "IO86HA", "20_120", "261008_1202", &[spot("1202", 14.0971, "A1A")]);
    up.pass(true);
    assert_eq!(up.status().upload_size, 999);
    assert_eq!(sp.files(), 1);
    // Timeouts, never under min_spots.
    {
        let mut n = net.lock().unwrap();
        n.state = Box::new(|_| Net::Up);
        n.spot_s = 1000.0;
    }
    for _ in 0..3 {
        up.pass(true);
    }
    assert_eq!(up.status().upload_size, 20);
    assert_eq!(sp.rejected(), 0);
}

#[test]
fn no_reply_and_server_errors_are_never_given_up_on() {
    let sp = Spool::new();
    let net = Arc::new(Mutex::new(Sim::new()));
    let mut n = 0;
    net.lock().unwrap().state = Box::new(move |_| {
        n += 1;
        if n > 50 {
            Net::Up
        } else if n % 2 == 1 {
            Net::BadGateway
        } else {
            Net::EmptyReply
        }
    });
    let up = Uploader::new(sim_opts(&net, &sp));
    up.queue("M9PSY", "IO86HA", "20_120", "261008_1200", &[spot("1200", 14.0971, "A1A"), spot("1200", 14.0972, "B1B")]);
    for _ in 0..51 {
        up.pass(true);
    }
    assert_eq!((sp.rejected(), sp.files()), (0, 0));
    assert_eq!(net.lock().unwrap().stored.len(), 2);
    assert_eq!(up.status().spots_rejected, 0);
    assert_eq!(up.status().network_errors, 50);
}

#[test]
fn spots_waiting_over_a_day_given_up_on_rejected_cleared_after_a_week() {
    let sp = Spool::new();
    let net = Arc::new(Mutex::new(Sim::new()));
    net.lock().unwrap().state = Box::new(|_| Net::Refused);
    let said = Arc::new(Mutex::new(vec![]));
    let mut o = sim_opts(&net, &sp);
    let s = said.clone();
    o.log = Some(Box::new(move |m| s.lock().unwrap().push(m)));
    let up = Uploader::new(o);
    let q = |band: &str, cycle: &str, s: Spot| up.queue("M9PSY", "IO86HA", band, cycle, &[s]);
    q("20_120", "261008_1200", spot("1200", 14.0971, "A1A")); // 30 min old
    q("40_120", "261007_1228", spot("1228", 7.0401, "B1B")); // 24 h 2 min old
    q("40_120", "261007_1232", spot("1232", 7.0402, "C1C")); // 23 h 58 min old
    q("40_120", "notacycle", spot("1232", 7.0402, "D1D")); // no cycle in its name: kept
    let aged = || said.lock().unwrap().iter().filter(|m| m.contains("waiting over 24 h")).count();
    up.pass(true);
    assert_eq!((sp.files(), sp.rejected()), (3, 1));
    assert_eq!((up.status().spots_expired, up.status().spots_rejected), (1, 1));
    assert_eq!(aged(), 1);
    // The next ages out 4 minutes on: given up on, said again only an hour on.
    net.lock().unwrap().t += 240.0;
    up.pass(true);
    assert_eq!(sp.rejected(), 2);
    assert_eq!(up.status().spots_expired, 2);
    assert_eq!(aged(), 1);
    net.lock().unwrap().t += 3600.0;
    up.pass(true);
    assert_eq!(aged(), 2);
    assert_eq!(sp.files(), 2);
    // A week on, rejected/ cleared.
    net.lock().unwrap().t += 7.0 * 24.0 * 3600.0;
    up.pass(true);
    assert_eq!(sp.rejected(), 0);
}

#[test]
fn a_slow_wsprnet_after_an_outage_the_backlog_cleared_nothing_lost() {
    // wsprnet refusing for 3 hours (5,400 spots waiting), then up but taking 0.8 s a spot. 999-spot uploads time out
    // there; the uploads shrink to what it takes in time and the backlog goes in about 2 hours.
    for finish in [false, true] {
        let sp = Spool::new();
        let net = Arc::new(Mutex::new(Sim::new()));
        let t0 = t_of(&net);
        let back = t0 + 3.0 * 3600.0;
        {
            let mut n = net.lock().unwrap();
            n.finish_after_timeout = finish;
            n.state = Box::new(move |t| if t < back { Net::Refused } else { Net::Up });
        }
        let mut st = Station::new(&net, &sp, |_| {});
        let (mut peak, mut timeouts_at_back, mut cleared) = (0usize, 0usize, 0.0);
        st.run(t0 + 12.0 * 3600.0, |s| {
            let w = s.up.status().waiting_spots;
            peak = peak.max(w);
            let n = s.net.lock().unwrap();
            if n.t < back {
                timeouts_at_back = n.timeouts;
            }
            if n.t > back && cleared == 0.0 && w <= 2 * 60 + 20 {
                cleared = n.t;
            }
        });
        let (timeouts, dupes, unanswered) = {
            let n = net.lock().unwrap();
            (n.timeouts, n.dupes_sent, n.unanswered)
        };
        figures(&format!(
            "after an outage ({}): peak {peak} waiting, cleared {} h after, timeouts {timeouts} ({} after), dupes {dupes}, upload size {}",
            if finish { "finishes" } else { "stops" },
            (cleared - back) / 3600.0,
            timeouts - timeouts_at_back,
            st.up.status().upload_size
        ));
        assert!(peak >= 5000, "peak {peak}");
        assert!(cleared > 0.0);
        assert!(cleared - back < 3.5 * 3600.0, "cleared {} h after", (cleared - back) / 3600.0);
        assert!(timeouts - timeouts_at_back <= 3);
        assert!(dupes <= unanswered);
        let [stored, waiting, rejected, twice] = st.account();
        assert_eq!(rejected, 0);
        assert!(waiting <= 2 * 60 + 20);
        assert_eq!(stored + waiting - twice, st.queued.len());
        assert_eq!(st.up.status().spots_rejected, 0);
    }
}

#[test]
fn wsprnet_down_for_longer_than_spots_are_kept() {
    let sp = Spool::new();
    let net = Arc::new(Mutex::new(Sim::new()));
    let t0 = t_of(&net);
    let back = t0 + 5.0 * 3600.0;
    {
        let mut n = net.lock().unwrap();
        n.spot_s = 0.1;
        n.state = Box::new(move |t| if t < back { Net::Refused } else { Net::Up });
    }
    let mut st = Station::new(&net, &sp, |o| {
        o.max_age_s = 2 * 3600;
        o.rejected_keep_s = 6 * 3600;
    });
    let mut peak = 0;
    st.run(back + 3600.0, |s| peak = peak.max(s.up.status().waiting_spots));
    assert!(peak <= 2 * 1800 + 200);
    let [stored, waiting, rejected, twice] = st.account();
    figures(&format!(
        "down 5 h: queued {}, stored {stored}, waiting {waiting}, rejected {rejected}, peak {peak}",
        st.queued.len()
    ));
    assert_eq!(stored + waiting + rejected - twice, st.queued.len());
    assert!(waiting <= 2 * 60 + 20);
    assert!(rejected >= 3 * 1800 && rejected <= 3 * 1800 + 600, "rejected {rejected}");
    assert!(stored >= 3 * 1800 - 600);
    net.lock().unwrap().t += 24.0 * 3600.0;
    st.up.pass(true);
    assert_eq!(sp.rejected(), 0);
}

#[test]
fn wsprnet_taking_spots_but_answering_with_nothing() {
    let sp = Spool::new();
    let net = Arc::new(Mutex::new(Sim::new()));
    let t0 = t_of(&net);
    let mut n = 0;
    net.lock().unwrap().state = Box::new(move |t| {
        if t > t0 + 6.0 * 3600.0 {
            return Net::Up;
        }
        n += 1;
        if n % 2 == 1 {
            Net::Up
        } else if n % 4 != 0 {
            Net::EmptyReply
        } else {
            Net::BadGateway
        }
    });
    let mut st = Station::new(&net, &sp, |_| {});
    st.run(t0 + 9.0 * 3600.0, |_| {});
    let [stored, waiting, rejected, twice] = st.account();
    let n = net.lock().unwrap();
    figures(&format!(
        "empty replies: queued {}, stored {stored}, waiting {waiting}, empty {}, dupes {}",
        st.queued.len(),
        n.empty,
        n.dupes_sent
    ));
    assert!(n.empty > 10);
    assert!(n.dupes_sent <= n.unanswered);
    assert_eq!(rejected, 0);
    assert!(waiting <= 2 * 60 + 20);
    assert_eq!(stored + waiting - twice, st.queued.len());
}

#[test]
fn after_a_small_upload_times_out_half_of_it_next() {
    let sp = Spool::new();
    let net = Arc::new(Mutex::new(Sim::new()));
    {
        let mut n = net.lock().unwrap();
        n.spot_s = 5.0;
        n.keep_on_timeout = false;
    }
    let up = Uploader::new(sim_opts(&net, &sp));
    let some: Vec<Spot> = (0..70).map(|i| spot("1200", 14.0970 + i as f64 * 1e-6, &format!("K{i}Z"))).collect();
    up.queue("M9PSY", "IO86HA", "20_120", "261008_1200", &some);
    up.pass(true);
    assert_eq!(net.lock().unwrap().timeouts, 1);
    assert_eq!(up.status().upload_size, 35);
    // 35 at 5 s a spot: 180 s, over half the timeout: cut to 35 x 120 / 180 = 23.
    up.pass(true);
    assert_eq!(net.lock().unwrap().timeouts, 1);
    assert_eq!(up.status().upload_size, 23);
    // A timeout of the next 23: half of them, raised to the least.
    net.lock().unwrap().spot_s = 1000.0;
    up.queue("M9PSY", "IO86HA", "20_120", "261008_1202", &[spot("1202", 14.0971, "A1A")]);
    up.pass(true);
    assert_eq!(net.lock().unwrap().timeouts, 2);
    assert_eq!(up.status().upload_size, 20);
    assert_eq!(sp.rejected(), 0);
}

#[test]
fn wsprnet_failing_two_requests_in_three_at_random() {
    let sp = Spool::new();
    let net = Arc::new(Mutex::new(Sim::new()));
    let mut seed: u32 = 12345;
    {
        let mut n = net.lock().unwrap();
        n.spot_s = 0.05;
        n.gateway_s = 18.0;
        n.state = Box::new(move |_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            match (seed >> 16) % 3 {
                0 => Net::Up,
                1 => Net::LateReset,
                _ => Net::BadGateway,
            }
        });
    }
    let t0 = t_of(&net);
    let mut st = Station::new(&net, &sp, |_| {});
    let mut peak = 0;
    st.run(t0 + 6.0 * 3600.0, |s| {
        if t_of(&s.net) > t0 + 1800.0 {
            peak = peak.max(s.up.status().waiting_spots);
        }
    });
    let [stored, waiting, rejected, twice] = st.account();
    figures(&format!(
        "random failures: queued {}, stored {stored}, waiting {waiting}, peak {peak}, posts {}",
        st.queued.len(),
        net.lock().unwrap().posts
    ));
    assert_eq!(rejected, 0);
    assert!(peak <= 900, "peak {peak}");
    assert_eq!(stored + waiting - twice, st.queued.len());
}

#[test]
fn wsprnet_slower_than_we_hear_the_newest_go_the_backlog_bounded() {
    // After an hour refusing, 3 s a spot: 1,150 an hour taken against 1,800 heard, for 9 hours, spots given up on
    // after 3 hours. Spots heard now go in minutes; what waits never passes 3 hours' worth; wsprnet is kept busy
    // with new spots, not dupes or timeouts.
    let sp = Spool::new();
    let net = Arc::new(Mutex::new(Sim::new()));
    let t0 = t_of(&net);
    {
        let mut n = net.lock().unwrap();
        n.spot_s = 3.0;
        n.state = Box::new(move |t| if t < t0 + 3600.0 { Net::Refused } else { Net::Up });
    }
    let mut st = Station::new(&net, &sp, |o| o.max_age_s = 3 * 3600);
    let (mut oldest, mut peak) = (0.0f64, 0usize);
    st.run(t0 + 10.0 * 3600.0, |s| {
        let u = s.up.status();
        peak = peak.max(u.waiting_spots);
        if u.oldest_waiting != 0 {
            oldest = oldest.max(t_of(&s.net) - u.oldest_waiting as f64);
        }
    });
    let [stored, waiting, rejected, twice] = st.account();
    let n = net.lock().unwrap();
    figures(&format!(
        "overload: queued {}, in two places {twice}, stored {stored}, waiting {waiting}, rejected {rejected}, peak {peak}, oldest {} h, timeouts {}, dupes {}, upload size {}",
        st.queued.len(),
        oldest / 3600.0,
        n.timeouts,
        n.dupes_sent,
        st.up.status().upload_size
    ));
    assert!(oldest <= 3.0 * 3600.0 + 130.0);
    assert!(peak <= 3 * 1800 + 200);
    assert!(rejected > 0);
    assert!(st.up.status().spots_expired as usize >= rejected); // ours counted too
    assert_eq!(stored + waiting + rejected - twice, st.queued.len());
    // wsprnet's whole time spent on new spots, near enough.
    let capacity = 9.0 * 3600.0 / (n.spot_s + n.overhead / 40.0);
    assert!(stored as f64 >= 0.8 * capacity);
    assert!(n.timeouts <= 5);
    assert!(n.dupes_sent <= n.unanswered);
    // Freshness: spots heard in the last 7 hours went in a median under 10 minutes.
    let mut delay: Vec<f64> = st
        .queued
        .iter()
        .filter(|(k, at)| **at > t0 + 3.0 * 3600.0 && n.stored.contains_key(*k))
        .map(|(k, at)| n.stored[k] - at)
        .collect();
    assert!(delay.len() > 1000);
    let mid = delay.len() / 2;
    delay.select_nth_unstable_by(mid, |a, b| a.partial_cmp(b).unwrap());
    figures(&format!("overload: median delay {:.6} s", delay[mid]));
    assert!(delay[mid] < 600.0);
}
