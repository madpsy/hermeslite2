//! Notifications: what the server's modules (and the pages) tell the operator, kept per session (the last 200, read
//! or not) so every page of a session shows the same history and read state. Each page of a session is sent each new
//! one (its toasts show in every page in view); one page only, the one focused most recently, is told to show it as a
//! system notification, so a session open on three devices doesn't ring three times. A 'server' action clicked in a
//! page comes back here and runs the handler registered for its `op`.
//!
//! A module posts with `app.notifier.post(To::Session(id) | To::All, Note::new("category", Level::Warn, "Title")…)`.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::extract::Query;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use wire::pb;
use wire::pb::server_message::Msg as S;

/// Kept per session, newest first.
pub const HISTORY: usize = 200;
const MAX_TITLE: usize = 200;
const MAX_BODY: usize = 2000;
const MAX_ACTIONS: usize = 4;
const MAX_JSON: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Success,
    Warn,
    Alarm,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Level::Info => "info",
            Level::Success => "success",
            Level::Warn => "warn",
            Level::Alarm => "alarm",
        }
    }
}

/// A button (or the click action) as the page runs it: `run` a handler registered in the page ('window.focus',
/// 'panel.open', 'tune', 'server', 'dismiss', 'snooze', …), `args` its arguments; `confirm` asked first; `needs_full`
/// signed-in pages only; `dismiss` (default true) the notification goes once clicked.
#[derive(Clone, Debug, Default)]
pub struct Action {
    pub label: String,
    pub run: String,
    pub args: Option<Value>,
    pub confirm: Option<String>,
    pub needs_full: bool,
    pub dismiss: Option<bool>,
}

impl Action {
    pub fn new(label: &str, run: &str, args: Option<Value>) -> Self {
        Action { label: label.into(), run: run.into(), args, ..Default::default() }
    }

    /// One the server runs (its handler registered for `op`), with more arguments if any.
    pub fn server(label: &str, op: &str, more: Value) -> Self {
        let mut args = json!({ "op": op });
        if let (Some(a), Value::Object(m)) = (args.as_object_mut(), more) {
            a.extend(m);
        }
        Action::new(label, "server", Some(args))
    }

    fn to_json(&self) -> Value {
        let mut o = json!({ "label": self.label, "run": self.run });
        let m = o.as_object_mut().unwrap();
        if let Some(a) = &self.args {
            m.insert("args".into(), a.clone());
        }
        if let Some(c) = &self.confirm {
            m.insert("confirm".into(), c.clone().into());
        }
        if self.needs_full {
            m.insert("needsFull".into(), true.into());
        }
        if let Some(d) = self.dismiss {
            m.insert("dismiss".into(), d.into());
        }
        o
    }
}

/// A notification being made (`Note::new(..).body(..).action(..)`), sent with `Notifier::post`.
#[derive(Clone, Debug)]
pub struct Note(pub pb::Note);

impl Note {
    pub fn new(category: &str, level: Level, title: &str) -> Self {
        Note(pb::Note {
            category: category.into(),
            level: level.name().into(),
            title: title.into(),
            ..Default::default()
        })
    }
    pub fn body(mut self, b: &str) -> Self {
        self.0.body = b.into();
        self
    }
    pub fn glyph(mut self, g: &str) -> Self {
        self.0.glyph = g.into();
        self
    }
    pub fn actions(mut self, a: &[Action]) -> Self {
        self.0.actions_json = Value::Array(a.iter().map(Action::to_json).collect()).to_string();
        self
    }
    pub fn click(mut self, a: Action) -> Self {
        self.0.click_json = a.to_json().to_string();
        self
    }
    pub fn sticky(mut self) -> Self {
        self.0.sticky = true;
        self
    }
    pub fn timeout_ms(mut self, ms: u32) -> Self {
        self.0.timeout_ms = ms;
        self
    }
    pub fn coalesce(mut self, key: &str) -> Self {
        self.0.coalesce = key.into();
        self
    }
    /// Its actions valid until then (ms since 1970).
    pub fn expires(mut self, ms: i64) -> Self {
        self.0.expires = ms;
        self
    }
    /// A repeat of it (`coalesce`) only freshens the one shown: no sound, no system notification, no toast that isn't
    /// on screen; read stays read.
    pub fn quiet(mut self) -> Self {
        self.0.quiet = true;
        self
    }
}

pub enum To {
    /// A saved session (its id), or a page's own (`Notifier::key`).
    Session(String),
    /// Every session with a page open.
    All,
}

/// A 'server' action clicked: who clicked, on what.
pub struct Act {
    pub session: String,
    pub page: u64,
    pub full: bool,
    pub note: pb::Note,
    pub args: Value,
}

type Handler = Arc<dyn Fn(&Notifier, &Act) -> Result<(), String> + Send + Sync>;

struct Page {
    session: String,
    full: bool,
    tx: mpsc::UnboundedSender<S>,
    /// When it was last focused (a count: higher is more recent; 0 never).
    focused_at: u64,
}

#[derive(Default)]
struct Inner {
    pages: HashMap<u64, Page>,
    history: HashMap<String, VecDeque<pb::Note>>,
    focus_count: u64,
}

#[derive(Default)]
pub struct Notifier {
    inner: Mutex<Inner>,
    handlers: Mutex<HashMap<String, Handler>>,
    seq: AtomicU64,
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// A notification made safe to keep and pass on: lengths limited, the level one of the four, the category a key,
/// the actions a short list of objects (a page's malformed ones dropped).
pub fn clean(mut n: pb::Note) -> pb::Note {
    n.title = cut(n.title.trim(), MAX_TITLE);
    n.body = cut(&n.body, MAX_BODY);
    n.glyph = cut(&n.glyph, 8);
    n.coalesce = cut(&n.coalesce, 100);
    n.category = cut(&n.category, 40).chars().filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c)).collect();
    if n.category.is_empty() {
        n.category = "other".into();
    }
    if !["info", "success", "warn", "alarm"].contains(&n.level.as_str()) {
        n.level = "info".into();
    }
    let action = |v: &Value| v.get("label").is_some_and(Value::is_string) && v.get("run").is_some_and(Value::is_string);
    n.actions_json = match serde_json::from_str::<Value>(&n.actions_json) {
        Ok(Value::Array(a)) if n.actions_json.len() <= MAX_JSON => {
            Value::Array(a.into_iter().filter(action).take(MAX_ACTIONS).collect()).to_string()
        }
        _ => String::new(),
    };
    if n.actions_json == "[]" {
        n.actions_json.clear();
    }
    n.click_json = match serde_json::from_str::<Value>(&n.click_json) {
        Ok(v) if action(&v) && n.click_json.len() <= MAX_JSON => v.to_string(),
        _ => String::new(),
    };
    n.timeout_ms = n.timeout_ms.min(600_000);
    n
}

/// Into a history (newest first): a repeat of an unexpired one with the same category and coalesce key updates it
/// (its id kept, `count` up, unread again, to the top); else added with a new id. The last `HISTORY` kept. Returns
/// the note as kept.
pub fn upsert(h: &mut VecDeque<pb::Note>, mut n: pb::Note, new_id: impl FnOnce() -> String) -> pb::Note {
    let same = (!n.coalesce.is_empty())
        .then(|| h.iter().position(|o| o.category == n.category && o.coalesce == n.coalesce))
        .flatten();
    match same.and_then(|i| h.remove(i)) {
        Some(old) => {
            n.id = old.id;
            n.count = old.count.max(1) + 1;
            // (a quiet repeat: read stays read)
            n.read = n.quiet && old.read;
        }
        None => {
            n.id = new_id();
            n.count = 1;
            n.read = false;
        }
    }
    h.push_front(n.clone());
    h.truncate(HISTORY);
    n
}

impl Notifier {
    pub fn new() -> Arc<Self> {
        Arc::new(Notifier::default())
    }

    /// The history key of a page: its saved session's id, else its user (a page with no saved session).
    pub fn key(saved: Option<&str>, user: &str) -> String {
        match saved {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => format!("user:{user}"),
        }
    }

    /// A page connected: what's sent to it from now on, and its session's history to start with.
    pub fn attach(&self, page: u64, session: &str, full: bool) -> (mpsc::UnboundedReceiver<S>, pb::NotifyHistory) {
        let (tx, rx) = mpsc::unbounded_channel();
        let mut g = self.inner.lock();
        g.pages.insert(page, Page { session: session.into(), full, tx, focused_at: 0 });
        let notes = g.history.get(session).map(|h| h.iter().cloned().collect()).unwrap_or_default();
        (rx, pb::NotifyHistory { notes })
    }

    /// The way to a page attached (for what else of its session's is sent to it).
    pub fn sender(&self, page: u64) -> Option<mpsc::UnboundedSender<S>> {
        self.inner.lock().pages.get(&page).map(|p| p.tx.clone())
    }

    pub fn detach(&self, page: u64) {
        self.inner.lock().pages.remove(&page);
    }

    /// A page focused: now the most recent of its session (whether it's in view the page judges for itself).
    pub fn focus(&self, page: u64) {
        let mut g = self.inner.lock();
        g.focus_count += 1;
        let at = g.focus_count;
        if let Some(p) = g.pages.get_mut(&page) {
            p.focused_at = at;
        }
    }

    /// The page of a session that shows system notifications: the one focused most recently (the first connected if
    /// none has been).
    fn chosen(g: &Inner, session: &str) -> Option<u64> {
        g.pages
            .iter()
            .filter(|(_, p)| p.session == session)
            .max_by_key(|(id, p)| (p.focused_at, std::cmp::Reverse(**id)))
            .map(|(id, _)| *id)
    }

    /// Post a notification (kept, and sent to the session's pages). Returns its id in each session it went to.
    pub fn post(&self, to: To, note: Note) -> Vec<String> {
        let mut n = clean(note.0);
        n.time = now_ms();
        let mut g = self.inner.lock();
        let sessions: Vec<String> = match to {
            To::Session(s) => vec![s],
            To::All => {
                let mut v: Vec<String> = g.pages.values().map(|p| p.session.clone()).collect();
                v.sort();
                v.dedup();
                v
            }
        };
        let mut ids = vec![];
        for s in sessions {
            let kept = upsert(g.history.entry(s.clone()).or_default(), n.clone(), || {
                format!("n{}", self.seq.fetch_add(1, Ordering::Relaxed) + 1)
            });
            let chosen = Self::chosen(&g, &s);
            for (id, p) in g.pages.iter().filter(|(_, p)| p.session == s) {
                let _ = p
                    .tx
                    .send(S::NotifyPosted(pb::NotifyPosted { note: Some(kept.clone()), system: chosen == Some(*id) }));
            }
            ids.push(kept.id);
        }
        ids
    }

    /// One a page posted: into its session's history and to all its pages.
    pub fn post_from(&self, page: u64, n: pb::Note) -> Option<String> {
        let s = self.inner.lock().pages.get(&page)?.session.clone();
        self.post(To::Session(s), Note(n)).pop()
    }

    /// Marked read by a page: for every page of its session.
    pub fn read(&self, page: u64, ids: &[String], all: bool) {
        let mut g = self.inner.lock();
        let Some(s) = g.pages.get(&page).map(|p| p.session.clone()) else { return };
        if let Some(h) = g.history.get_mut(&s) {
            for n in h.iter_mut().filter(|n| all || ids.contains(&n.id)) {
                n.read = true;
            }
        }
        for p in g.pages.values().filter(|p| p.session == s) {
            let _ = p.tx.send(S::NotifyRead(pb::NotifyRead { ids: ids.to_vec(), all }));
        }
    }

    /// The session's history cleared.
    pub fn clear(&self, page: u64) {
        let mut g = self.inner.lock();
        let Some(s) = g.pages.get(&page).map(|p| p.session.clone()) else { return };
        g.history.remove(&s);
        for p in g.pages.values().filter(|p| p.session == s) {
            let _ = p.tx.send(S::NotifyHistory(pb::NotifyHistory { notes: vec![] }));
        }
    }

    /// What the server does for a 'server' action whose args say `{"op": op}`.
    pub fn handle(&self, op: &str, f: impl Fn(&Notifier, &Act) -> Result<(), String> + Send + Sync + 'static) {
        self.handlers.lock().insert(op.into(), Arc::new(f));
    }

    /// A 'server' action clicked in a page (`action`: its place in the list, -1 the click action). Refused: unknown,
    /// gone from the history, expired, signed-in pages only, not a 'server' action, no handler for it.
    pub fn act(&self, page: u64, id: &str, action: i32) -> Result<(), String> {
        let (session, full, note) = {
            let g = self.inner.lock();
            let p = g.pages.get(&page).ok_or("this page isn't known")?;
            let n = g
                .history
                .get(&p.session)
                .and_then(|h| h.iter().find(|n| n.id == id))
                .ok_or("that notification is gone")?;
            (p.session.clone(), p.full, n.clone())
        };
        if note.expires != 0 && now_ms() > note.expires {
            return Err("that notification's actions have expired".into());
        }
        let a: Value = if action < 0 {
            serde_json::from_str(&note.click_json).map_err(|_| "it has no click action")?
        } else {
            serde_json::from_str::<Vec<Value>>(&note.actions_json)
                .ok()
                .and_then(|v| v.into_iter().nth(action as usize))
                .ok_or("no such action")?
        };
        if a.get("run").and_then(Value::as_str) != Some("server") {
            return Err("not an action the server runs".into());
        }
        if a.get("needsFull").and_then(Value::as_bool) == Some(true) && !full {
            return Err("sign in to do that".into());
        }
        let args = a.get("args").cloned().unwrap_or(Value::Null);
        let op = args.get("op").and_then(Value::as_str).unwrap_or("").to_string();
        let h = self.handlers.lock().get(&op).cloned().ok_or_else(|| format!("the server has nothing for \"{op}\""))?;
        h(self, &Act { session, page, full, note, args })
    }
}

#[derive(Deserialize)]
pub struct ChimeQ {
    #[serde(default)]
    level: String,
}

/// GET /api/notify/chime.wav?level=: the notification sound (made here: the page only plays it). Two notes rising;
/// for a warning three, for an alarm a fast repeated pair; "ding" (a QSO logged) one bell-like note.
pub async fn chime_wav(Query(q): Query<ChimeQ>) -> Response {
    ([(header::CONTENT_TYPE, "audio/wav"), (header::CACHE_CONTROL, "max-age=86400")], chime(&q.level)).into_response()
}

pub fn chime(level: &str) -> Vec<u8> {
    const RATE: u32 = 22050;
    let notes: &[(f32, f32)] = match level {
        "alarm" => &[(988.0, 0.09), (740.0, 0.09), (988.0, 0.09), (740.0, 0.09), (988.0, 0.09), (740.0, 0.12)],
        "warn" => &[(660.0, 0.11), (660.0, 0.11), (880.0, 0.16)],
        "ding" => &[],
        _ => &[(784.0, 0.1), (1046.5, 0.18)],
    };
    let mut pcm: Vec<i16> = vec![];
    if level == "ding" {
        // (a bell: E6 with a fainter partial at 2.76 times it, ringing out over 0.7 s)
        let (f, d) = (1318.5f32, 0.7f32);
        let n = (d * RATE as f32) as usize;
        for i in 0..n {
            let t = i as f32 / RATE as f32;
            let env = (t / 0.003).min(1.0) * (-(t / d) * 5.0).exp();
            let tau = std::f32::consts::TAU;
            let x = 0.8 * (tau * f * t).sin() + 0.2 * (-(t / d) * 6.0).exp() * (tau * 2.76 * f * t).sin();
            pcm.push((0.35 * env * x * i16::MAX as f32) as i16);
        }
    }
    for &(f, d) in notes {
        let n = (d * RATE as f32) as usize;
        for i in 0..n {
            let t = i as f32 / RATE as f32;
            // (a soft start and a decay: no clicks)
            let env = (t / 0.005).min(1.0) * (-(t / d) * 3.0).exp();
            pcm.push((0.35 * env * (std::f32::consts::TAU * f * t).sin() * i16::MAX as f32) as i16);
        }
    }
    let data = (pcm.len() * 2) as u32;
    let mut w = Vec::with_capacity(44 + data as usize);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&RATE.to_le_bytes());
    w.extend_from_slice(&(RATE * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data.to_le_bytes());
    for s in pcm {
        w.extend_from_slice(&s.to_le_bytes());
    }
    w
}

/// The server's own handlers: the panel's Test (its 'server' button echoes back).
pub fn builtin(n: &Notifier) {
    n.handle("test.echo", |n, a| {
        let what = a.args.get("say").and_then(Value::as_str).unwrap_or("");
        n.post(
            To::Session(a.session.clone()),
            Note::new("test", Level::Success, "The server ran the test's action")
                .body(&format!(
                    "It came back from notification {}{}.",
                    a.note.id,
                    if what.is_empty() { String::new() } else { format!(" saying \"{}\"", cut(what, 100)) }
                ))
                .glyph("↩"),
        );
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain(rx: &mut mpsc::UnboundedReceiver<S>) -> Vec<S> {
        let mut v = vec![];
        while let Ok(m) = rx.try_recv() {
            v.push(m);
        }
        v
    }

    fn posted(v: &[S]) -> Vec<(String, bool, u32)> {
        v.iter()
            .filter_map(|m| match m {
                S::NotifyPosted(p) => p.note.as_ref().map(|n| (n.title.clone(), p.system, n.count)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn notes_are_cleaned() {
        let n = clean(pb::Note {
            title: format!("  {}  ", "x".repeat(300)),
            level: "panic".into(),
            category: "a b/c".into(),
            actions_json: r#"[{"label":"A","run":"tune"},{"run":"nolabel"},5,{"label":"B","run":"x"},{"label":"C","run":"x"},{"label":"D","run":"x"},{"label":"E","run":"x"}]"#.into(),
            click_json: "not json".into(),
            timeout_ms: 9_999_999,
            ..Default::default()
        });
        assert_eq!(
            (n.title.len(), n.level.as_str(), n.category.as_str(), n.click_json.as_str(), n.timeout_ms),
            (200, "info", "abc", "", 600_000)
        );
        let a: Vec<Value> = serde_json::from_str(&n.actions_json).unwrap();
        assert_eq!(a.iter().map(|x| x["label"].as_str().unwrap()).collect::<Vec<_>>(), ["A", "B", "C", "D"]);
        assert_eq!(clean(pb::Note { actions_json: "[1]".into(), ..Default::default() }).actions_json, "");
        assert_eq!(clean(pb::Note::default()).category, "other");
    }

    #[test]
    fn a_quiet_repeat_keeps_read_and_is_marked() {
        let mut h = VecDeque::new();
        let mut k = 0;
        let mut id = || {
            k += 1;
            format!("n{k}")
        };
        let n = |q: bool| pb::Note {
            category: "wanted.cq".into(),
            title: "3D2AG".into(),
            coalesce: "3D2AG:20m:FT8".into(),
            quiet: q,
            ..Default::default()
        };
        let first = upsert(&mut h, n(true), &mut id);
        assert_eq!((first.count, first.read, first.quiet), (1, false, true), "the first is new, unread");
        h[0].read = true;
        let again = upsert(&mut h, n(true), &mut id);
        assert_eq!((again.id, again.count, again.read), (first.id.clone(), 2, true), "freshened, still read");
        let loud = upsert(&mut h, n(false), &mut id);
        assert_eq!((loud.count, loud.read), (3, false), "a repeat that isn't quiet is unread again");
    }

    #[test]
    fn repeats_coalesce_and_the_history_is_kept_to_200() {
        let mut h = VecDeque::new();
        let mut k = 0;
        let mut id = || {
            k += 1;
            format!("n{k}")
        };
        let n = |t: &str, c: &str| pb::Note {
            category: "spot".into(),
            title: t.into(),
            coalesce: c.into(),
            ..Default::default()
        };
        let a = upsert(&mut h, n("one", "k"), &mut id);
        upsert(&mut h, n("other", ""), &mut id);
        h[1].read = true;
        let again = upsert(&mut h, n("one again", "k"), &mut id);
        assert_eq!((again.id.as_str(), again.count, again.read), (a.id.as_str(), 2, false));
        assert_eq!(
            h.iter().map(|n| n.title.as_str()).collect::<Vec<_>>(),
            ["one again", "other"],
            "to the top, not stacked"
        );
        // another category with the same key: its own
        let other =
            upsert(&mut h, pb::Note { category: "test".into(), coalesce: "k".into(), ..Default::default() }, &mut id);
        assert_eq!(other.count, 1);
        for i in 0..250 {
            upsert(&mut h, n(&format!("{i}"), ""), &mut id);
        }
        assert_eq!(h.len(), HISTORY);
        assert_eq!(h[0].title, "249");
    }

    #[test]
    fn pages_of_a_session_share_history_and_read_state_and_one_shows_system_notifications() {
        let nf = Notifier::default();
        let (mut a, _) = nf.attach(1, "s1", true);
        let (mut b, _) = nf.attach(2, "s1", true);
        let (mut other, _) = nf.attach(3, "s2", true);
        // none focused yet: the first connected
        nf.post(To::Session("s1".into()), Note::new("test", Level::Info, "hello"));
        assert_eq!(posted(&drain(&mut a)), [("hello".to_string(), true, 1)]);
        assert_eq!(posted(&drain(&mut b)), [("hello".to_string(), false, 1)]);
        assert!(drain(&mut other).is_empty(), "another session's pages: nothing");
        // b focused: b's; then a focused again: a's
        nf.focus(2);
        nf.post(To::Session("s1".into()), Note::new("test", Level::Info, "two"));
        assert_eq!((posted(&drain(&mut a))[0].1, posted(&drain(&mut b))[0].1), (false, true));
        nf.focus(1);
        let ids = nf.post(To::Session("s1".into()), Note::new("test", Level::Warn, "three").coalesce("c"));
        assert_eq!((posted(&drain(&mut a))[0].1, posted(&drain(&mut b))[0].1), (true, false));
        // coalesced: the same id, counted
        let again = nf.post(To::Session("s1".into()), Note::new("test", Level::Warn, "three").coalesce("c"));
        assert_eq!(again, ids);
        assert_eq!(posted(&drain(&mut b)), [("three".to_string(), false, 2)]);
        drain(&mut a);
        // read in one page: every page of the session told, and a page connecting later sees it read
        nf.read(2, &ids, false);
        for rx in [&mut a, &mut b] {
            assert!(matches!(&drain(rx)[..], [S::NotifyRead(r)] if r.ids == ids && !r.all));
        }
        let (mut c, hist) = nf.attach(4, "s1", false);
        assert_eq!(
            hist.notes.iter().map(|n| (n.title.as_str(), n.read)).collect::<Vec<_>>(),
            [("three", true), ("two", false), ("hello", false)]
        );
        nf.read(4, &[], true);
        assert!(nf.attach(5, "s1", true).1.notes.iter().all(|n| n.read));
        nf.detach(5);
        // to all sessions; a page gone gets nothing (and isn't chosen)
        nf.detach(1);
        drain(&mut c);
        drain(&mut b);
        nf.post(To::All, Note::new("test", Level::Info, "everyone"));
        assert_eq!(posted(&drain(&mut other)), [("everyone".to_string(), true, 1)]);
        assert_eq!(posted(&drain(&mut b)), [("everyone".to_string(), true, 1)], "b: the most recent focus left");
        assert!(!posted(&drain(&mut c))[0].1);
        // cleared: every page told
        nf.clear(4);
        assert!(matches!(&drain(&mut b)[..], [S::NotifyHistory(h)] if h.notes.is_empty()));
        assert!(nf.attach(6, "s1", true).1.notes.is_empty());
        // a page's own post: its session's, to all its pages
        let id = nf
            .post_from(
                2,
                pb::Note {
                    title: "from the page".into(),
                    level: "success".into(),
                    category: "test".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(posted(&drain(&mut c)).iter().any(|p| p.0 == "from the page"));
        assert!(id.starts_with('n'));
        assert_eq!(nf.post_from(99, pb::Note::default()), None);
    }

    #[test]
    fn server_actions_run_their_handler_with_checks() {
        let nf = Notifier::default();
        builtin(&nf);
        let (mut a, _) = nf.attach(1, "s", true);
        let (_b, _) = nf.attach(2, "s", false);
        let id = nf.post(
            To::Session("s".into()),
            Note::new("test", Level::Info, "Test").actions(&[
                Action::new("Focus", "window.focus", Some(json!({"id": "p-notify"}))),
                Action::server("Echo", "test.echo", json!({"say": "hi"})),
                Action { needs_full: true, ..Action::server("Full only", "test.echo", json!({})) },
                Action::server("Nobody", "nothing.here", json!({})),
            ]),
        )[0]
        .clone();
        drain(&mut a);
        assert_eq!(nf.act(1, &id, 0).unwrap_err(), "not an action the server runs");
        nf.act(1, &id, 1).unwrap();
        let p = posted(&drain(&mut a));
        assert_eq!(p[0].0, "The server ran the test's action");
        assert_eq!(nf.act(2, &id, 2).unwrap_err(), "sign in to do that");
        assert!(nf.act(1, &id, 2).is_ok());
        assert!(nf.act(1, &id, 3).unwrap_err().contains("nothing for \"nothing.here\""));
        assert_eq!(nf.act(1, &id, 9).unwrap_err(), "no such action");
        assert_eq!(nf.act(1, &id, -1).unwrap_err(), "it has no click action");
        assert_eq!(nf.act(1, "n999", 1).unwrap_err(), "that notification is gone");
        assert_eq!(nf.act(7, &id, 1).unwrap_err(), "this page isn't known");
        // expired: refused
        let old = nf.post(
            To::Session("s".into()),
            Note::new("test", Level::Info, "old")
                .actions(&[Action::server("Echo", "test.echo", json!({}))])
                .expires(now_ms() - 1),
        )[0]
        .clone();
        assert!(nf.act(1, &old, 0).unwrap_err().contains("expired"));
        let click = nf.post(
            To::Session("s".into()),
            Note::new("test", Level::Info, "c").click(Action::server("Echo", "test.echo", json!({}))),
        )[0]
        .clone();
        assert!(nf.act(1, &click, -1).is_ok());
    }

    #[test]
    fn the_chime_is_a_wav() {
        for l in ["", "warn", "alarm", "ding"] {
            let w = chime(l);
            assert_eq!(&w[0..4], b"RIFF");
            assert_eq!(&w[8..16], b"WAVEfmt ");
            assert_eq!(u32::from_le_bytes(w[40..44].try_into().unwrap()) as usize, w.len() - 44);
            assert!(w.len() > 44 + 22050 / 5);
        }
        assert!(chime("alarm").len() > chime("info").len());
        assert_eq!(Notifier::key(Some("abc"), "u"), "abc");
        assert_eq!(Notifier::key(Some(""), "u"), "user:u");
        assert_eq!(Notifier::key(None, "u"), "user:u");
    }
}
