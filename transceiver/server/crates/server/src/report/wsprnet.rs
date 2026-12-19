//! WSPR spots to wsprnet.org in MEPT uploads, as the skimmer sends them (its wsprnet.cpp, ported step for
//! step): each band's spots for a cycle (one a call) a file in the spool, under a directory for the reporter,
//! CALL_GRID ('/' in a call as '='). Each look at the spool (every 10 s): once there are spot files, their number has
//! not changed since the last look and no cycle is still being gathered (or more than 15 wait), for each reporter's
//! directory, the newest spots waiting, up to the upload size, sorted as sort -k 1,1 -k 2,2 -k 6,6n (date, time,
//! frequency; ties by the whole line), its own call dropped (grep -iw), sent in one MEPT upload: a multipart POST of
//! version, allmept (the spots), call and grid (6 characters: wsprnet takes no more) to
//! http://wsprnet.org/meptspots.php. Its reply read:
//!   "N out of M spot(s) added"  sent (0 of M too: not offered again)
//!   "Upload limit ... reached"  refused: not offered again; but with "N out of M spot(s) added" (100 dupes, or 1000
//!                               spots) the first M lines sent are done and the rest offered again
//!   a server error (5xx), or a reply with no text: as no reply
//!   anything else               offered again, up to 10 times in all (the count kept in the spool, across restarts)
//!   no reply (a network error)  offered again, until it gets through
//! The upload size follows how fast wsprnet answers: up to 999 spots, half of what was sent after a timeout, cut to
//! what it takes in 40% of the timeout after a slow reply, doubled after a quick reply to a full upload, never under
//! 20. Newest first: a backlog never holds back what is heard now. What is given up on is kept in the directory's
//! rejected/ 7 days; spots waiting more than 24 h (by their cycle) are given up on too; a network error is waited on
//! longer each time (10 s to 1 min).
//!
//! One uploader serves every reporter (each session's station); `queue` takes the reporter's call and grid. The
//! attempts file's lines are "N path" read to the line's end (the skimmer reads the path as one word, which a spool
//! under a directory with a space in its name, as macOS's Application Support, would break).

use super::wspr::{Spot, mept_line, words};
use regex::Regex;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

const ATTEMPTS_FILE: &str = "upload_attempts.txt";
const REJECTED_DIR: &str = "rejected";

/// One upload as it went: its reporter, the spots offered, and what came of it ("added", "refused": an upload
/// limit, "unreadable", "no reply").
#[derive(Clone, Debug, Default)]
pub struct UploadReport {
    #[allow(dead_code)]
    pub at: i64,
    pub call: String,
    pub grid: String,
    pub outcome: String,
    pub reply: String,
    pub offered: u64,
    pub added: u64,
    /// The MEPT lines sent.
    pub lines: Vec<String>,
}

/// A reply: its HTTP status and body.
pub struct Reply {
    pub status: u16,
    pub body: String,
}

type Hook<T> = Option<Box<dyn Fn(T) + Send + Sync>>;

pub struct Options {
    /// What wsprnet shows as the software.
    pub version: String,
    pub url: String,
    /// Where spot files wait, a directory a reporter under it.
    pub spool: PathBuf,
    /// In one upload (wsprnet's limit is 1000).
    pub max_spots: i32,
    /// The upload size never cut below this.
    pub min_spots: i32,
    /// Spots waiting longer (by their cycle) given up on.
    pub max_age_s: i64,
    /// rejected/ files kept this long (by their cycle).
    pub rejected_keep_s: i64,
    /// Unreadable replies before giving up.
    pub max_attempts: i32,
    /// More files than this: upload without waiting for the cycles still being gathered.
    pub max_files_wait: usize,
    /// An upload's (curl -m 300).
    pub timeout_s: i32,
    /// How often the spool is looked at.
    pub look_s: i32,
    /// The reporter's own call left out.
    pub drop_own_call: bool,
    /// Cycles still being gathered (pages still sending theirs): uploads wait for none.
    pub decoders_busy: Option<Box<dyn Fn() -> usize + Send + Sync>>,
    pub log: Hook<String>,
    pub on_upload: Hook<UploadReport>,
    /// Spots given up on after max_attempts unreadable replies (kept in rejected/); those refused are told by
    /// on_upload alone.
    pub on_given_up: Hook<usize>,
    /// Tests: the time (seconds since 1970, UTC), and the POST in place of HTTP (Err for no reply).
    pub clock: Option<Box<dyn Fn() -> f64 + Send + Sync>>,
    #[allow(clippy::type_complexity)]
    pub post: Option<Box<dyn Fn(&str, &str, u64) -> Result<Reply, String> + Send + Sync>>,
}

impl Options {
    pub fn new(version: &str, spool: PathBuf) -> Options {
        Options {
            version: version.into(),
            url: "http://wsprnet.org/meptspots.php".into(),
            spool,
            max_spots: 999,
            min_spots: 20,
            max_age_s: 24 * 3600,
            rejected_keep_s: 7 * 24 * 3600,
            max_attempts: 10,
            max_files_wait: 15,
            timeout_s: 300,
            look_s: 10,
            drop_own_call: true,
            decoders_busy: None,
            log: None,
            on_upload: None,
            on_given_up: None,
            clock: None,
            post: None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    /// POSTs that got a reply.
    pub uploads: u64,
    pub spots_offered: u64,
    /// As wsprnet said.
    pub spots_added: u64,
    /// Given up on (kept in rejected/), expired included.
    pub spots_rejected: u64,
    /// Of those, waiting over max_age_s.
    pub spots_expired: u64,
    pub network_errors: u64,
    pub waiting_spots: usize,
    pub waiting_files: usize,
    /// The oldest waiting spot's cycle (0: none).
    pub oldest_waiting: i64,
    /// Spots the next upload may hold.
    pub upload_size: i32,
    /// What wsprnet said (said()).
    pub last_reply: String,
    pub last_at: i64,
    /// The last failure, "" after a success.
    pub last_error: String,
}

struct Inner {
    last_count: usize,
    /// After a network error.
    retry_at: f64,
    /// The upload size now.
    batch: i32,
    /// When expiry was last logged.
    expired_said: f64,
    expired_unsaid: usize,
    net_failures: i32,
}

pub struct Uploader {
    o: Options,
    inner: Mutex<Inner>,
    st: Mutex<Status>,
}

// ---- files

fn c_isspace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r')
}

fn lines_of(path: &Path) -> Vec<String> {
    let Ok(b) = std::fs::read(path) else { return vec![] };
    String::from_utf8_lossy(&b).split('\n').filter(|l| !l.is_empty()).map(str::to_string).collect()
}

fn uint_of(s: &str) -> Option<u64> {
    if s.is_empty() || s.len() > 18 || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

fn trim(s: &str) -> &str {
    s.trim_matches(c_isspace)
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn is_spot_file(p: &Path) -> bool {
    let n = file_name(p);
    n.len() > 10 && n.ends_with("_spots.txt")
}

/// A directory's spot files, oldest cycle first (their names start YYMMDD_HHMM).
fn spot_files(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|r| r.flatten().map(|e| e.path()).filter(|p| p.is_file() && is_spot_file(p)).collect())
        .unwrap_or_default();
    out.sort();
    out
}

fn cycle_of(p: &Path) -> String {
    file_name(p).chars().take(11).collect()
}

/// A spot file's cycle ("YYMMDD_HHMM", its name's start) as seconds since 1970, UTC; -1 if its name does not start
/// with one.
fn cycle_time(p: &Path) -> f64 {
    let n = file_name(p);
    let b = n.as_bytes();
    if b.len() < 11 || b[6] != b'_' {
        return -1.0;
    }
    if [0, 1, 2, 3, 4, 5, 7, 8, 9, 10].iter().any(|&i| !b[i].is_ascii_digit()) {
        return -1.0;
    }
    let two = |i: usize| ((b[i] - b'0') * 10 + (b[i + 1] - b'0')) as i64;
    let mut y = 2000 + two(0);
    let (m, d, hh, mm) = (two(2), two(4), two(7), two(9));
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 {
        return -1.0;
    }
    // Days since 1970-01-01 (days_from_civil).
    y -= (m <= 2) as i64;
    let era = y / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    days as f64 * 86400.0 + (hh * 3600 + mm * 60) as f64
}

/// Lines added to the end of a file (rejected/'s, which a file of the same name may have reached before).
fn append_lines(path: &Path, lines: &[String]) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let mut s = String::new();
        for l in lines {
            s.push_str(l);
            s.push('\n');
        }
        let _ = f.write_all(s.as_bytes());
    }
}

/// A spot file rewritten with these lines (written whole, renamed into place), or removed if none.
fn rewrite(path: &Path, lines: &[String]) {
    if lines.is_empty() {
        let _ = std::fs::remove_file(path);
        return;
    }
    let tmp = path.with_file_name(format!(".{}.tmp", file_name(path)));
    let mut s = String::new();
    for l in lines {
        s.push_str(l);
        s.push('\n');
    }
    if std::fs::write(&tmp, s).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

// ---- replies

/// Regex's '.' as ECMAScript's (the skimmer's std::regex): anything but a line's end.
static ADDED: LazyLock<Regex> = LazyLock::new(|| Regex::new("spot[^\n\r\u{2028}\u{2029}]* added").unwrap());
static LIMIT: LazyLock<Regex> = LazyLock::new(|| Regex::new("Upload limit[^\n\r\u{2028}\u{2029}]*reached").unwrap());
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new("<[^>]*>").unwrap());
static N_OF_M: LazyLock<Regex> = LazyLock::new(|| Regex::new("([0-9]{1,18}) out of ([0-9]{1,18}) spot").unwrap());

impl Uploader {
    pub fn new(mut o: Options) -> Uploader {
        o.max_spots = o.max_spots.max(1);
        o.min_spots = o.min_spots.clamp(1, o.max_spots);
        let batch = o.max_spots;
        let _ = std::fs::create_dir_all(&o.spool);
        Uploader {
            inner: Mutex::new(Inner {
                last_count: 0,
                retry_at: 0.0,
                batch,
                expired_said: 0.0,
                expired_unsaid: 0,
                net_failures: 0,
            }),
            st: Mutex::new(Status { upload_size: batch, ..Default::default() }),
            o,
        }
    }

    fn say(&self, m: String) {
        match &self.o.log {
            Some(f) => f(m),
            None => tracing::info!("{m}"),
        }
    }

    pub fn status(&self) -> Status {
        self.st.lock().unwrap().clone()
    }

    pub fn spool(&self) -> &Path {
        &self.o.spool
    }

    /// The reporter directory's name for a call and grid (CALL_GRID, '/' as '=').
    pub fn reporter_dir(call: &str, grid: &str) -> String {
        format!("{}_{grid}", call.replace('/', "="))
    }

    /// And back: the call is the name up to its last '_' ('=' made '/' again), the grid what follows its first.
    pub fn reporter_of(dir: &str) -> Option<(String, String)> {
        let first = dir.find('_')?;
        let last = dir.rfind('_')?;
        if first == 0 || first + 1 >= dir.len() {
            return None;
        }
        Some((dir[..last].replace('=', "/"), dir[first + 1..].to_string()))
    }

    /// A band's spots for one cycle ("YYMMDD_HHMM"), each already one a call, for a reporter: a file a band, in
    /// frequency order; one with none too (flushed at the next upload). Written whole, then renamed into place; the
    /// spool made again if it has gone. False if the file could not be written (said).
    pub fn queue(&self, call: &str, grid: &str, band: &str, cycle: &str, spots: &[Spot]) -> bool {
        let dir = self.o.spool.join(Self::reporter_dir(call, grid));
        let _ = std::fs::create_dir_all(&dir);
        let tmp = dir.join(format!(".{cycle}_{band}.tmp"));
        let to = dir.join(format!("{cycle}_{band}_spots.txt"));
        let mut sorted = spots.to_vec();
        sorted.sort_by(|a, b| a.freq_mhz.partial_cmp(&b.freq_mhz).unwrap_or(std::cmp::Ordering::Equal)); // (stable)
        let mut s = String::new();
        for x in &sorted {
            s.push_str(&mept_line(x));
            s.push('\n');
        }
        if let Err(e) = std::fs::write(&tmp, s) {
            self.say(format!("wsprnet: cannot write {}: {e}: {} spots of {cycle} lost", tmp.display(), spots.len()));
            let _ = std::fs::remove_file(&tmp);
            return false;
        }
        if let Err(e) = std::fs::rename(&tmp, &to) {
            self.say(format!(
                "wsprnet: cannot move {} to {} ({e}): {} spots lost",
                tmp.display(),
                to.display(),
                spots.len()
            ));
            let _ = std::fs::remove_file(&tmp);
            return false;
        }
        true
    }

    /// Whether a spot line is of a call (grep -iw CALL).
    pub fn has_word(line: &str, call: &str) -> bool {
        if call.is_empty() {
            return false;
        }
        let word_char = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
        let l = line.to_ascii_lowercase();
        let c = call.to_ascii_lowercase();
        let (lb, cb) = (l.as_bytes(), c.as_bytes());
        let mut from = 0;
        while let Some(i) = l[from..].find(&c).map(|i| from + i) {
            let before = i == 0 || !word_char(lb[i - 1]);
            let after = i + cb.len() >= lb.len() || !word_char(lb[i + cb.len()]);
            if before && after {
                return true;
            }
            from = i + 1;
            while from < l.len() && !l.is_char_boundary(from) {
                from += 1;
            }
            if from >= l.len() {
                break;
            }
        }
        false
    }

    /// A reply as the log shows it: its HTML tags out, the line saying how many were added (or the upload limit) if
    /// there is one, else its last line with any text.
    pub fn said(reply: &str) -> String {
        // Each line with its HTML tags taken out and its spaces closed up.
        let mut lines = vec![];
        for l in reply.split('\n') {
            let t = TAG.replace_all(l, " ");
            let mut out = String::new();
            for c in t.chars() {
                let space = c_isspace(c);
                if space && (out.is_empty() || out.ends_with(' ')) {
                    continue;
                }
                out.push(if space { ' ' } else { c });
            }
            let out = trim(&out).to_string();
            if !out.is_empty() {
                lines.push(out);
            }
        }
        let mut pick = String::new();
        for l in &lines {
            if ADDED.is_match(l) || LIMIT.is_match(l) {
                pick = l.clone();
            }
        }
        if pick.is_empty()
            && let Some(l) = lines.last()
        {
            pick = l.clone();
        }
        if pick.is_empty() {
            pick = "(nothing but markup)".into();
        }
        if pick.len() > 300 {
            let mut n = 300;
            while !pick.is_char_boundary(n) {
                n -= 1;
            }
            pick = format!("{}...", &pick[..n]);
        }
        pick
    }

    /// The counts in "N out of M spot(s) added" (awk '/spot.* added/{print $1 " " $4}'), if exactly one line says so
    /// and both are numbers: (added, offered).
    pub fn counts(reply: &str) -> Option<(u64, u64)> {
        let mut got: Vec<String> = vec![];
        for l in reply.split('\n') {
            if !ADDED.is_match(l) {
                continue;
            }
            let w = words(l);
            got.push(w.first().map_or(String::new(), |s| s.to_string()));
            got.push(w.get(3).map_or(String::new(), |s| s.to_string()));
        }
        if got.len() != 2 {
            return None;
        }
        Some((uint_of(&got[0])?, uint_of(&got[1])?))
    }

    /// The multipart body and its content type, as curl -F sends them.
    pub fn form(version: &str, spots: &str, call: &str, grid: &str, boundary: &str) -> (String, String) {
        let mut b = String::new();
        let field = |b: &mut String, name: &str, value: &str| {
            b.push_str(&format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"));
        };
        field(&mut b, "version", version);
        b.push_str(&format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"allmept\"; filename=\"spots.txt\"\r\nContent-Type: text/plain\r\n\r\n{spots}\r\n"
        ));
        field(&mut b, "call", call);
        field(&mut b, "grid", grid);
        b.push_str(&format!("--{boundary}--\r\n"));
        (b, format!("multipart/form-data; boundary={boundary}"))
    }

    fn now(&self) -> f64 {
        match &self.o.clock {
            Some(c) => c(),
            None => std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64()),
        }
    }

    fn give_up(&self, dir: &Path, files: &[PathBuf], why: &str) -> usize {
        let to = dir.join(REJECTED_DIR);
        let _ = std::fs::create_dir_all(&to);
        let mut n = 0;
        for f in files {
            let lines = lines_of(f);
            n += lines.len();
            append_lines(&to.join(file_name(f)), &lines);
            let _ = std::fs::remove_file(f);
        }
        self.st.lock().unwrap().spots_rejected += n as u64;
        self.say(format!("wsprnet: gave up on {n} spots in {} files (kept in {}): {why}", files.len(), to.display()));
        n
    }

    /// Spots waiting more than max_age_s, by their cycle, moved to rejected/; rejected/'s files older than
    /// rejected_keep_s deleted. Said at most once an hour (a long outage ages out a cycle every 2 minutes).
    fn expire(&self, inner: &mut Inner, dir: &Path, t: f64) -> usize {
        let to = dir.join(REJECTED_DIR);
        let mut n = 0;
        for f in spot_files(dir) {
            let c = cycle_time(&f);
            if c < 0.0 || t - c <= self.o.max_age_s as f64 {
                continue;
            }
            let _ = std::fs::create_dir_all(&to);
            let lines = lines_of(&f);
            n += lines.len();
            append_lines(&to.join(file_name(&f)), &lines);
            let _ = std::fs::remove_file(&f);
        }
        if let Ok(rd) = std::fs::read_dir(&to) {
            for e in rd.flatten() {
                let p = e.path();
                let c = cycle_time(&p);
                if p.is_file() && c >= 0.0 && t - c > self.o.rejected_keep_s as f64 {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
        if n > 0 {
            let mut st = self.st.lock().unwrap();
            st.spots_rejected += n as u64;
            st.spots_expired += n as u64;
        }
        inner.expired_unsaid += n;
        if inner.expired_unsaid > 0 && t - inner.expired_said >= 3600.0 {
            self.say(format!(
                "wsprnet: gave up on {} spots waiting over {} h (kept in {})",
                inner.expired_unsaid,
                self.o.max_age_s / 3600,
                to.display()
            ));
            inner.expired_said = t;
            inner.expired_unsaid = 0;
        }
        n
    }

    /// One more failed try for each file offered, counted in a file (a restart does not start them again), those
    /// tried max_attempts times returned; entries whose file is gone pruned.
    fn bump_attempts(&self, dir: &Path, files: &[PathBuf]) -> Vec<PathBuf> {
        let path = dir.join(ATTEMPTS_FILE);
        let mut tries: BTreeMap<String, i32> = BTreeMap::new();
        for l in lines_of(&path) {
            let l = l.trim_start_matches(c_isspace);
            let Some((n, f)) = l.split_once(' ') else { continue };
            if let Ok(n) = n.parse::<i32>()
                && Path::new(f).exists()
            {
                tries.insert(f.to_string(), n);
            }
        }
        let mut exhausted = vec![];
        for f in files {
            let key = f.to_string_lossy().into_owned();
            let n = tries.get(&key).copied().unwrap_or(0) + 1;
            if n >= self.o.max_attempts {
                exhausted.push(f.clone());
                tries.remove(&key);
            } else {
                tries.insert(key, n);
            }
        }
        let mut s = String::new();
        for (f, n) in &tries {
            s.push_str(&format!("{n} {f}\n"));
        }
        let _ = std::fs::write(&path, s);
        exhausted
    }

    /// One look at the spool: an upload for each reporter with spots, if one is due. `force`: whether or not cycles
    /// are still being gathered and the files have settled (tests).
    pub fn pass(&self, force: bool) {
        let mut inner = self.inner.lock().unwrap();
        let t = self.now();
        // Every reporter's directory, and all their files together.
        let mut dirs = vec![];
        let (mut files, mut spots) = (0usize, 0usize);
        let mut oldest = 0.0;
        let _ = std::fs::create_dir_all(&self.o.spool);
        let mut entries: Vec<PathBuf> = std::fs::read_dir(&self.o.spool)
            .map(|r| r.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect())
            .unwrap_or_default();
        entries.sort();
        for d in entries {
            self.expire(&mut inner, &d, t);
            let f = spot_files(&d);
            if f.is_empty() {
                continue;
            }
            files += f.len();
            for x in &f {
                spots += lines_of(x).len();
                let c = cycle_time(x);
                if c >= 0.0 && (oldest == 0.0 || c < oldest) {
                    oldest = c;
                }
            }
            dirs.push(d);
        }
        {
            let mut st = self.st.lock().unwrap();
            st.waiting_files = files;
            st.waiting_spots = spots;
            st.oldest_waiting = oldest as i64;
        }
        if files == 0 {
            inner.last_count = 0;
            return;
        }
        if !force {
            if t < inner.retry_at {
                return;
            }
            // Wait for the number of files to settle and for no cycle to be being gathered, unless more than 15
            // wait already.
            let settled = files == inner.last_count;
            inner.last_count = files;
            let busy = self.o.decoders_busy.as_ref().is_some_and(|f| f() > 0);
            if files <= self.o.max_files_wait && (!settled || busy) {
                return;
            }
        }
        // All spots in an upload come from one reporter: one upload each.
        for d in dirs {
            let Some((call, grid)) = Self::reporter_of(&file_name(&d)) else { continue };
            self.upload(&mut inner, &d, &call, &grid, t);
            if inner.retry_at > t {
                break; // no reply: the rest wait too
            }
        }
    }

    fn http_post(&self, body: &str, content_type: &str, timeout_ms: u64) -> Result<Reply, String> {
        if let Some(p) = &self.o.post {
            return p(body, content_type, timeout_ms);
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_millis(timeout_ms)))
            .http_status_as_error(false)
            .user_agent(concat!("hl2trx/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        let mut r = agent
            .post(&self.o.url)
            .header("Content-Type", content_type)
            .send(body.as_bytes())
            .map_err(|e| e.to_string())?;
        let status = r.status().as_u16();
        let b = r.body_mut().with_config().limit(4 << 20).read_to_vec().map_err(|e| e.to_string())?;
        Ok(Reply { status, body: String::from_utf8_lossy(&b).into_owned() })
    }

    fn upload(&self, inner: &mut Inner, dir: &Path, call: &str, grid: &str, t: f64) {
        let files = spot_files(dir); // oldest cycle first

        // The newest cycles' files, until they hold an upload's worth; each file's lines, and which are ours (never
        // sent; dropped when it is rewritten).
        struct File {
            path: PathBuf,
            lines: Vec<String>,
            own: Vec<bool>,
            /// Done or given up on.
            gone: Vec<bool>,
        }
        let mut picked: Vec<File> = vec![];
        let mut sendable = 0usize;
        let mut i = files.len();
        while i > 0 && sendable < inner.batch as usize {
            let cycle = cycle_of(&files[i - 1]);
            let mut j = i;
            while j > 0 && cycle_of(&files[j - 1]) == cycle {
                j -= 1;
            }
            for f in &files[j..i] {
                let lines = lines_of(f);
                let own: Vec<bool> = lines.iter().map(|l| self.o.drop_own_call && Self::has_word(l, call)).collect();
                let mine = own.iter().filter(|&&o| o).count();
                // Nothing to send in it (a cycle with nothing heard, or only our own call): flushed.
                if mine == lines.len() {
                    let _ = std::fs::remove_file(f);
                    continue;
                }
                sendable += lines.len() - mine;
                let n = lines.len();
                picked.push(File { path: f.clone(), lines, own, gone: vec![false; n] });
            }
            i = j;
        }

        // Their lines, sorted as sort -k 1,1 -k 2,2 -k 6,6n (ties by the whole line, as sort's last resort); the
        // newest upload's worth sent.
        struct Line {
            text: String,
            date: String,
            time: String,
            freq: f64,
            file: usize,
            line: usize,
        }
        let mut lines: Vec<Line> = vec![];
        for (fi, f) in picked.iter_mut().enumerate() {
            for k in 0..f.lines.len() {
                if f.own[k] {
                    continue;
                }
                let w = words(&f.lines[k]);
                if w.len() < 6 {
                    f.own[k] = true; // not a spot line: dropped
                    continue;
                }
                let (date, time, freq) = (w[0].to_string(), w[1].to_string(), atof(w[5]));
                lines.push(Line { text: f.lines[k].clone(), date, time, freq, file: fi, line: k });
            }
        }
        lines.sort_by(|a, b| {
            a.date
                .cmp(&b.date)
                .then_with(|| a.time.cmp(&b.time))
                .then_with(|| a.freq.partial_cmp(&b.freq).unwrap_or(std::cmp::Ordering::Equal))
                .then_with(|| a.text.cmp(&b.text))
        });
        let batch = inner.batch as usize;
        if lines.len() > batch {
            lines.drain(..lines.len() - batch);
        }
        if lines.is_empty() {
            for f in &picked {
                rewrite(&f.path, &[]);
            }
            return;
        }

        // The first `done` lines sent done; with `reject`, every line sent given up on (to rejected/). Each picked
        // file rewritten with what is left of it.
        let settle = |picked: &mut Vec<File>, done: usize, reject: bool| {
            let mut refused: Vec<Vec<String>> = vec![vec![]; picked.len()];
            for (i, l) in lines.iter().enumerate() {
                if i < done || reject {
                    picked[l.file].gone[l.line] = true;
                }
                if reject {
                    refused[l.file].push(l.text.clone());
                }
            }
            for (i, f) in picked.iter().enumerate() {
                let keep: Vec<String> =
                    (0..f.lines.len()).filter(|&k| !f.own[k] && !f.gone[k]).map(|k| f.lines[k].clone()).collect();
                if !refused[i].is_empty() {
                    let _ = std::fs::create_dir_all(dir.join(REJECTED_DIR));
                    append_lines(&dir.join(REJECTED_DIR).join(file_name(&f.path)), &refused[i]);
                }
                rewrite(&f.path, &keep);
            }
        };
        // The files a sent line is in.
        let sent_files = |picked: &Vec<File>| -> Vec<PathBuf> {
            let mut inn = vec![false; picked.len()];
            for l in &lines {
                inn[l.file] = true;
            }
            picked.iter().enumerate().filter(|(i, _)| inn[*i]).map(|(_, f)| f.path.clone()).collect()
        };

        let mut spots = String::new();
        for l in &lines {
            spots.push_str(&l.text);
            spots.push('\n');
        }
        let grid6: String = grid.chars().take(6).collect();
        let mut report = UploadReport {
            at: t as i64,
            call: call.into(),
            grid: grid6.clone(),
            offered: lines.len() as u64,
            lines: lines.iter().map(|l| l.text.clone()).collect(),
            ..Default::default()
        };
        let tell = |report: &mut UploadReport, outcome: &str, reply: &str, added: u64| {
            if let Some(f) = &self.o.on_upload {
                report.outcome = outcome.into();
                report.reply = reply.into();
                report.added = added;
                f(report.clone());
            }
        };
        let timeout = self.o.timeout_s as f64;
        let set_batch = |inner: &mut Inner, n: i32| {
            inner.batch = n.clamp(self.o.min_spots, self.o.max_spots);
            self.st.lock().unwrap().upload_size = inner.batch;
        };
        // After a timeout, half of what was sent (not of the limit: a 70-spot upload that timed out is followed by
        // 35, not 499).
        let half = (lines.len().min(batch) / 2) as i32;
        // No reply, or a server error: everything kept for the next try, waited on longer each time (10 s, 20 s,
        // 40 s, then each minute).
        let no_reply = |inner: &mut Inner, report: &mut UploadReport, why: &str, at: f64| {
            inner.net_failures += 1;
            let wait = 60.min(self.o.look_s << (inner.net_failures - 1).min(5));
            inner.retry_at = at + wait as f64;
            {
                let mut st = self.st.lock().unwrap();
                st.network_errors += 1;
                st.last_error = format!("no reply: {why}");
            }
            self.say(format!("wsprnet: no reply ({why}); {} spots kept, offered again in {wait} s", lines.len()));
            tell(report, "no reply", why, 0);
        };

        // The upload.
        let boundary = format!("------------------------{:016x}", (getrandom::u64().unwrap_or(0x1234_5678_9abc_def0)));
        let (body, ctype) = Self::form(&self.o.version, &spots, call, &grid6, &boundary);
        let t0 = self.now();
        let got = match self.http_post(&body, &ctype, self.o.timeout_s as u64 * 1000) {
            Ok(r) => r,
            Err(e) => {
                let t1 = self.now();
                // It took the whole timeout: wsprnet is slower than the upload is big. Halved.
                if t1 - t0 >= 0.8 * timeout {
                    set_batch(inner, half);
                }
                no_reply(inner, &mut report, &e, t1);
                return;
            }
        };
        let t1 = self.now();
        let took = (t1 - t0).max(0.0);
        let reply = &got.body;
        let last = Self::said(reply);

        // The upload size from how long it took for the spots wsprnet looked at: cut to 40% of the timeout's worth
        // if it took over half of it, doubled if a full upload took under a quarter.
        let pace = |inner: &mut Inner, looked_at: u64, may_grow: bool| {
            if looked_at == 0 {
                return;
            }
            if took > 0.5 * timeout {
                let n = inner.batch.min((looked_at as f64 * 0.4 * timeout / took) as i32);
                set_batch(inner, n);
            } else if may_grow && took < 0.25 * timeout && lines.len() >= inner.batch as usize {
                let n = inner.batch * 2;
                set_batch(inner, n);
            }
        };

        let (mut added, mut offered) = (0u64, 0u64);
        // An upload limit's counts, if it gave them: on its line, after it (not counts(), which wants them first).
        let is_limit = LIMIT.is_match(reply);
        let mut limit_counts = false;
        if is_limit && let Some(m) = N_OF_M.captures(&last) {
            added = m[1].parse().unwrap_or(0);
            offered = m[2].parse().unwrap_or(0);
            limit_counts = added <= offered;
        }
        let readable = limit_counts
            || is_limit
            || match Self::counts(reply) {
                Some((a, o)) => {
                    (added, offered) = (a, o);
                    true
                }
                None => false,
            };
        if !readable && (got.status >= 500 || last == "(nothing but markup)") {
            // A server error, or a reply with nothing to read: wsprnet in trouble (it may have taken them: sent
            // again, they come back as dupes). As no reply. The size cut only if it was slow to come.
            pace(inner, lines.len() as u64, false);
            let why = if got.status >= 500 {
                format!(
                    "HTTP {}{}",
                    got.status,
                    if last == "(nothing but markup)" { String::new() } else { format!(": {last}") }
                )
            } else {
                "a reply with nothing in it".into()
            };
            no_reply(inner, &mut report, &why, t1);
            return;
        }
        inner.net_failures = 0;
        inner.retry_at = 0.0;
        {
            let mut st = self.st.lock().unwrap();
            st.uploads += 1;
            st.spots_offered += lines.len() as u64;
            st.last_reply = last.clone();
            st.last_at = t1 as i64;
        }

        if limit_counts && offered > 0 && (offered as usize) < lines.len() {
            // "Upload limit of 1000 spots or 100 dupes reached. N out of M spot(s) added": wsprnet stopped after the
            // first M lines as sent: those are done, the rest stay in the spool, offered again.
            pace(inner, offered, false);
            settle(&mut picked, offered as usize, false);
            {
                let mut st = self.st.lock().unwrap();
                st.spots_added += added;
                st.last_error = last.clone();
            }
            self.say(format!(
                "wsprnet: {last}: the first {offered} of {} spots done, the other {} offered again",
                lines.len(),
                lines.len() - offered as usize
            ));
            report.offered = offered;
            report.lines.truncate(offered as usize);
            tell(&mut report, "added", &last, added);
            return;
        }
        if limit_counts && offered as usize >= lines.len() {
            // All of them seen: done, as "N out of M added" alone.
            pace(inner, lines.len() as u64, false);
            settle(&mut picked, lines.len(), false);
            {
                let mut st = self.st.lock().unwrap();
                st.spots_added += added;
                st.last_error.clear();
            }
            tell(&mut report, "added", &last, added);
            return;
        }
        if is_limit {
            // Refused outright: the spots sent kept in rejected/, not offered again.
            settle(&mut picked, 0, true);
            {
                let mut st = self.st.lock().unwrap();
                st.spots_rejected += lines.len() as u64;
                st.last_error = last.clone();
            }
            self.say(format!(
                "wsprnet: gave up on {} spots (kept in {}): wsprnet refused them: {last}",
                lines.len(),
                dir.join(REJECTED_DIR).display()
            ));
            tell(&mut report, "refused", &last, 0);
            return;
        }
        if !readable {
            // It did not say it took them: offered again, up to max_attempts.
            let exhausted = self.bump_attempts(dir, &sent_files(&picked));
            if !exhausted.is_empty() {
                let n = self.give_up(
                    dir,
                    &exhausted,
                    &format!("not taken in {} tries; it said: {last}", self.o.max_attempts),
                );
                if n > 0
                    && let Some(f) = &self.o.on_given_up
                {
                    f(n);
                }
            } else {
                self.say(format!("wsprnet: a reply that does not say the spots were added ({last}); offered again"));
            }
            self.st.lock().unwrap().last_error = format!("unreadable reply: {last}");
            tell(&mut report, "unreadable", &last, 0);
            return;
        }
        pace(inner, offered.min(lines.len() as u64), true);
        {
            let mut st = self.st.lock().unwrap();
            st.spots_added += added;
            st.last_error.clear();
        }
        if added == 0 {
            self.say(format!("wsprnet: 0 of {offered} spots added; not offered again"));
        } else if added != offered {
            self.say(format!("wsprnet: {added} of {offered} spots added"));
        }
        settle(&mut picked, lines.len(), false);
        tell(&mut report, "added", &last, added);
    }
}

/// C's atof: the longest number at the start, else 0.
fn atof(s: &str) -> f64 {
    let mut end = s.len();
    while end > 0 {
        if let Ok(v) = s[..end].parse::<f64>() {
            return v;
        }
        end -= 1;
        while end > 0 && !s.is_char_boundary(end) {
            end -= 1;
        }
    }
    0.0
}

#[cfg(test)]
#[path = "wsprnet_tests.rs"]
mod tests;
