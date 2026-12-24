//! Callsign lookups, from each source in the operator's order until one has the call: QRZ.com (`qrz`, with an
//! account), HamQTH.com (with an account: free) and callook.info (US calls, from the FCC's licences: no account).
//! A source that hasn't the call, or can't be reached, gives way to the next. Every record is in QRZ.com's names for
//! its fields, whichever it came from, so the pages read one kind; and says where it's from.
//!
//! - HamQTH: its API v2 (<https://www.hamqth.com/developers>): a login (POST) gives a token good for an hour, sent
//!   with each lookup; or an API key made on its site (`hqk_...`), typed in place of the password, is sent as it is. A
//!   password it refused isn't tried again until it's changed: it shuts out an address that keeps trying one.
//! - callook: <https://callook.info/api_reference.php>, JSON.
//!
//! As QRZ.com's, their records and pictures are kept a week, and a call they haven't a day.

use crate::qrz::{self, Account, CACHE_MS, Found, NOT_FOUND_MS, Qrz, Record};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};

const ORDER: &str = "lookup.order";
const HAMQTH_ACCOUNT: &str = "hamqth.account";
const HAMQTH: &str = "https://www.hamqth.com/api/v2";
const CALLOOK: &str = "https://callook.info";
/// HamQTH's token is good for an hour: a little less.
const TOKEN_LIFE: Duration = Duration::from_secs(55 * 60);

/// Every source, in the order they're asked unless the operator says otherwise.
pub const SOURCES: [&str; 3] = ["qrz", "hamqth", "callook"];

pub fn name(source: &str) -> &'static str {
    match source {
        "qrz" => "QRZ.com",
        "hamqth" => "HamQTH",
        _ => "callook.info",
    }
}

/// A request: a GET, or a POST of JSON; the bearer's token with it ("": none).
pub struct Ask<'a> {
    pub url: String,
    pub bearer: &'a str,
    pub post: Option<Value>,
}
/// Its answer, status and body; or why there was none, without the address or anything secret.
pub type Fetch = Arc<dyn Fn(&Ask) -> Result<(u16, String), String> + Send + Sync>;

/// A source as the operator has it: whether it's asked.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Place {
    pub key: String,
    pub on: bool,
}

/// What asking them came to.
#[derive(Debug, PartialEq)]
pub enum Answer {
    Found(Box<Found>),
    /// None of these has it.
    None(Vec<&'static str>),
}

pub struct Lookup {
    db: Arc<station::Db>,
    pub qrz: Arc<Qrz>,
    order: Mutex<Vec<Place>>,
    hamqth: Mutex<Option<Account>>,
    token: Mutex<Option<(String, Instant)>>,
    /// Why HamQTH refused the account as it is.
    refused: Mutex<Option<String>>,
    /// One request to each at a time: a call asked twice at once is fetched once.
    one: [Mutex<()>; 2],
    fetch: Fetch,
    fetch_image: qrz::FetchImage,
}

impl Lookup {
    pub fn new(db: Arc<station::Db>) -> Lookup {
        let q = Arc::new(Qrz::new(db.clone()));
        Lookup::with(db, q, http(), qrz::http_image())
    }

    pub fn with(db: Arc<station::Db>, qrz: Arc<Qrz>, fetch: Fetch, fetch_image: qrz::FetchImage) -> Lookup {
        let order = db.setting(ORDER).and_then(|j| serde_json::from_str::<Vec<Place>>(&j).ok()).unwrap_or_default();
        let hamqth = db
            .setting(HAMQTH_ACCOUNT)
            .and_then(|j| serde_json::from_str::<Account>(&j).ok())
            .filter(|a| !a.user.is_empty());
        Lookup {
            db,
            qrz,
            order: Mutex::new(whole(order)),
            hamqth: Mutex::new(hamqth),
            token: Mutex::new(None),
            refused: Mutex::new(None),
            one: [Mutex::new(()), Mutex::new(())],
            fetch,
            fetch_image,
        }
    }

    /// A source's account: its user name, and whether a password is kept.
    pub fn account(&self, source: &str) -> (String, bool) {
        match source {
            "qrz" => self.qrz.account(),
            "hamqth" => {
                self.hamqth.lock().as_ref().map(|a| (a.user.clone(), !a.password.is_empty())).unwrap_or_default()
            }
            _ => Default::default(),
        }
    }

    /// Whether a source has what it needs to be asked.
    fn able(&self, source: &str) -> bool {
        source == "callook" || self.account(source).1
    }

    /// The sources as a page shows them, in their order.
    pub fn sources(&self) -> Value {
        let order = self.order.lock().clone();
        Value::Array(
            order
                .iter()
                .map(|p| {
                    let (user, set) = self.account(&p.key);
                    json!({ "key": p.key, "on": p.on, "user": user, "password_set": set, "able": self.able(&p.key) })
                })
                .collect(),
        )
    }

    pub fn set_order(&self, order: Vec<Place>) {
        let order = whole(order);
        self.db.set_setting(ORDER, serde_json::to_string(&order).ok().as_deref());
        *self.order.lock() = order;
    }

    pub fn set_account(&self, source: &str, user: &str, password: &str) {
        if source == "qrz" {
            return self.qrz.set_account(user, password);
        }
        let mut a = self.hamqth.lock();
        let next = qrz::next_account(a.as_ref(), user, password);
        self.db.set_setting(HAMQTH_ACCOUNT, next.as_ref().and_then(|a| serde_json::to_string(a).ok()).as_deref());
        *a = next;
        *self.token.lock() = None;
        *self.refused.lock() = None;
    }

    /// An account tried as typed (what's empty: as kept), nothing kept: what to say of it.
    pub fn test(&self, source: &str, user: &str, password: &str) -> Result<String, String> {
        if source == "callook" {
            let a = self.ask_callook("W1AW")?;
            return if a.is_some() { Ok("answering".into()) } else { Err("callook.info gave no record".into()) };
        }
        let kept = self.hamqth.lock().clone();
        let a = qrz::next_account(
            kept.as_ref(),
            if user.trim().is_empty() { kept.as_ref().map_or("", |k| &k.user) } else { user },
            password,
        )
        .filter(|a| !a.password.is_empty())
        .ok_or("no user name and password to try")?;
        let token = self.login(&a)?;
        // (an API key's checked only by using it)
        match self.get_hamqth(&a.user, &token)? {
            401 | 403 => Err(NO_KEY.into()),
            _ => {
                if kept.as_ref() == Some(&a) {
                    *self.refused.lock() = None;
                }
                Ok("signed in".into())
            }
        }
    }

    /// A call from the first source that has it (each one's kept record first, unless `fresh`).
    pub fn lookup(&self, raw: &str, fresh: bool) -> Result<Answer, String> {
        let call = qrz::normalise(raw);
        if call.is_empty() || call.len() > 16 || !call.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err("not a call".into());
        }
        let order = self.order.lock().clone();
        let on: Vec<&str> = order.iter().filter(|p| p.on && self.able(&p.key)).map(|p| p.key.as_str()).collect();
        let (mut none, mut wrong) = (Vec::new(), Vec::new());
        for &s in on.iter().filter(|s| **s != "callook" || us_call(&call)) {
            let r = match s {
                "qrz" => self.qrz.lookup(&call, fresh),
                "hamqth" => self.kept_or(0, "hamqth", &call, fresh, || self.ask_hamqth(&call)),
                _ => self.kept_or(1, "callook", &call, fresh, || self.ask_callook(&call)),
            };
            match r {
                Ok(Some(mut f)) => {
                    f.source = s.to_string();
                    return Ok(Answer::Found(Box::new(f)));
                }
                Ok(None) => none.push(name(s)),
                Err(e) => {
                    tracing::info!("lookup: {}: {e}", name(s));
                    wrong.push(if e.contains(name(s)) { e } else { format!("{}: {e}", name(s)) });
                }
            }
        }
        if !wrong.is_empty() {
            return Err(wrong.join("; "));
        }
        if none.is_empty() {
            return Err(if on.is_empty() {
                "no source to look calls up with: set one in Radios, under Callsign lookup".into()
            } else {
                "callook.info has US calls only: for the rest, set a QRZ.com or HamQTH account in Radios".into()
            });
        }
        Ok(Answer::None(none))
    }

    /// A call's picture, as kept with its record from a source.
    pub fn image(&self, source: &str, raw: &str) -> Option<(Vec<u8>, String)> {
        if source != "hamqth" {
            return self.qrz.image(raw);
        }
        let call = qrz::normalise(raw);
        let (j, _) = self.db.cached("hamqth", &call, CACHE_MS)?;
        let f = serde_json::from_str::<Option<Found>>(&j).ok()??;
        if f.image.is_empty() {
            return None;
        }
        Some((self.db.cached_data("hamqth", &call)?, f.image))
    }

    fn kept(&self, source: &str, call: &str, since: i64) -> Option<Option<Found>> {
        let (j, at) = self.db.cached(source, call, CACHE_MS).filter(|(_, at)| *at > since)?;
        match serde_json::from_str::<Option<Found>>(&j).ok()? {
            None if station::now_ms() - at >= NOT_FOUND_MS => None,
            f => Some(f),
        }
    }

    fn kept_or(
        &self,
        gate: usize,
        source: &str,
        call: &str,
        fresh: bool,
        ask: impl Fn() -> Result<Option<Record>, String>,
    ) -> Result<Option<Found>, String> {
        let started = station::now_ms();
        if !fresh && let Some(f) = self.kept(source, call, 0) {
            return Ok(f);
        }
        let _one = self.one[gate].lock();
        if let Some(f) = self.kept(source, call, if fresh { started } else { 0 }) {
            return Ok(f);
        }
        let mut data = Vec::new();
        let found = ask()?.map(|record| {
            let mut f = Found { record, at_ms: station::now_ms(), ..Default::default() };
            if let Some(u) = f.record.get("image").filter(|u| u.starts_with("https://www.hamqth.com/")) {
                match (self.fetch_image)(u) {
                    Ok((d, t)) => (data, f.image) = (d, t),
                    Err(e) => tracing::info!("lookup: {call}'s picture: {e}"),
                }
            }
            f
        });
        if let Ok(j) = serde_json::to_string(&found) {
            self.db.put_cached(source, call, &j, &data, CACHE_MS);
        }
        Ok(found)
    }

    // HamQTH

    fn login(&self, a: &Account) -> Result<String, String> {
        if a.password.starts_with("hqk_") {
            return Ok(a.password.clone());
        }
        let (status, body) = (self.fetch)(&Ask {
            url: format!("{HAMQTH}/login"),
            bearer: "",
            post: Some(json!({ "callsign": a.user, "password": a.password })),
        })?;
        match status {
            200 => serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| v.get("token").and_then(Value::as_str).map(str::to_string))
                .filter(|t| !t.is_empty())
                .ok_or_else(|| "HamQTH gave no session".into()),
            401 | 403 => Err(NO_LOGIN.into()),
            429 => Err("HamQTH is refusing logins for a while, after too many wrong passwords".into()),
            s => Err(format!("HamQTH answered HTTP {s}")),
        }
    }

    /// The status a lookup of `call` with `token` gives.
    fn get_hamqth(&self, call: &str, token: &str) -> Result<u16, String> {
        self.callbook(call, token).map(|(s, _)| s)
    }

    fn callbook(&self, call: &str, token: &str) -> Result<(u16, String), String> {
        let call: String = call.chars().filter(char::is_ascii_alphanumeric).collect();
        (self.fetch)(&Ask { url: format!("{HAMQTH}/callbook/{call}?app=hl2trx"), bearer: token, post: None })
    }

    fn ask_hamqth(&self, call: &str) -> Result<Option<Record>, String> {
        if let Some(e) = &*self.refused.lock() {
            return Err(e.clone());
        }
        let a = self.hamqth.lock().clone().ok_or("no HamQTH account: set one in Radios")?;
        let refuse = |e: &str| {
            *self.refused.lock() = Some(e.to_string());
            Err(e.to_string())
        };
        for again in [true, false] {
            let kept = self.token.lock().as_ref().filter(|(_, at)| at.elapsed() < TOKEN_LIFE).map(|(t, _)| t.clone());
            let token = match kept {
                Some(t) => t,
                None => match self.login(&a) {
                    Ok(t) => {
                        *self.token.lock() = Some((t.clone(), Instant::now()));
                        t
                    }
                    Err(e) if e == NO_LOGIN => return refuse(NO_LOGIN),
                    Err(e) => return Err(e),
                },
            };
            let (status, body) = self.callbook(call, &token)?;
            return match status {
                200 => serde_json::from_str(&body)
                    .ok()
                    .and_then(|v| hamqth_record(&v))
                    .map(Some)
                    .ok_or_else(|| "HamQTH's answer couldn't be read".into()),
                404 => Ok(None),
                401 if again && !a.password.starts_with("hqk_") => {
                    *self.token.lock() = None;
                    continue;
                }
                401 | 403 => refuse(NO_KEY),
                s => Err(format!("HamQTH answered HTTP {s}")),
            };
        }
        unreachable!("the second try always answers")
    }

    // callook.info

    fn ask_callook(&self, call: &str) -> Result<Option<Record>, String> {
        let (status, body) = (self.fetch)(&Ask { url: format!("{CALLOOK}/{call}/json"), bearer: "", post: None })?;
        if status != 200 {
            return Err(format!("callook.info answered HTTP {status}"));
        }
        let v: Value = serde_json::from_str(&body).map_err(|_| "callook.info's answer couldn't be read".to_string())?;
        match v.get("status").and_then(Value::as_str) {
            Some("VALID") => Ok(callook_record(&v).filter(|r| r.get("call").is_some_and(|c| c == call))),
            Some("INVALID") => Ok(None),
            Some("UPDATING") => Err("callook.info is taking in the FCC's new licences: try again in a while".into()),
            _ => Err("callook.info's answer couldn't be read".into()),
        }
    }
}

const NO_LOGIN: &str = "HamQTH refused the user name and password: put them right in Radios";
const NO_KEY: &str = "HamQTH refused the API key: make a new one on HamQTH, and put it in Radios";

/// An order with every source in it once: those missing after the others, on.
fn whole(order: Vec<Place>) -> Vec<Place> {
    let mut out: Vec<Place> = Vec::new();
    for p in order.into_iter().chain(SOURCES.map(|k| Place { key: k.into(), on: true })) {
        if SOURCES.contains(&p.key.as_str()) && !out.iter().any(|o| o.key == p.key) {
            out.push(p);
        }
    }
    out
}

/// Whether a call is one the FCC gives (AA to AL, K, N, W; a district; one to three letters).
pub fn us_call(call: &str) -> bool {
    let Some(d) = call.find(|c: char| c.is_ascii_digit()) else { return false };
    let (p, s) = (&call[..d], &call[d + 1..]);
    let p = p.as_bytes();
    let prefix = match p {
        [b'K' | b'N' | b'W'] => true,
        [b'K' | b'N' | b'W', b] => b.is_ascii_uppercase(),
        [b'A', b] => (b'A'..=b'L').contains(b),
        _ => false,
    };
    prefix && (1..=3).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_uppercase())
}

/// A value anywhere in `v`, by its path: text, a number, a yes or no ("1", "0"); "" for none.
fn at(v: &Value, path: &str) -> String {
    match v.pointer(path) {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => if *b { "1" } else { "0" }.into(),
        _ => String::new(),
    }
}

fn record(p: Vec<(&str, String)>) -> Record {
    p.into_iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k.to_string(), v)).collect()
}

/// A whole name in two: all but its last word, and that.
fn first_last(n: &str) -> (String, String) {
    match n.trim().rsplit_once(' ') {
        Some((a, b)) => (a.trim().into(), b.into()),
        None => (n.trim().into(), String::new()),
    }
}

fn hamqth_record(v: &Value) -> Option<Record> {
    let g = |p: &str| at(v, p);
    let call = g("/callsign").to_ascii_uppercase();
    if call.is_empty() {
        return None;
    }
    let nick = g("/nick");
    let full = g("/name");
    let (first, last) = if full.is_empty() { (nick.clone(), String::new()) } else { first_last(&full) };
    let street = v
        .pointer("/address/street")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ")
        })
        .unwrap_or_default();
    let or = |a: String, b: String| if a.is_empty() { b } else { a };
    let post = if g("/qsl/bureau") == "1" || g("/qsl/direct") == "1" { "1".to_string() } else { String::new() };
    // (3.0 as 3: whole hours, as the other has them)
    let utc = g("/utcOffset").trim_end_matches(".0").to_string();
    Some(record(vec![
        ("call", call),
        ("nickname", if first.eq_ignore_ascii_case(&nick) { String::new() } else { nick }),
        ("fname", first),
        ("name", last),
        ("addr1", street),
        ("addr2", or(g("/qth"), g("/address/city"))),
        ("state", g("/region/usState")),
        ("county", g("/region/usCounty")),
        ("zip", g("/address/zip")),
        ("country", g("/country")),
        ("dxcc", g("/dxcc")),
        ("cqzone", g("/cq")),
        ("ituzone", g("/itu")),
        ("GMTOffset", utc),
        ("lat", g("/location/lat")),
        ("lon", g("/location/lon")),
        ("grid", g("/location/grid")),
        ("iota", g("/iota")),
        ("qslmgr", g("/qsl/via")),
        ("lotw", g("/qsl/lotw")),
        ("eqsl", g("/qsl/eqsl")),
        ("mqsl", post),
        ("email", g("/email")),
        ("born", g("/birthYear")),
        ("url", g("/links/web")),
        ("image", g("/picture")),
    ]))
}

/// The FCC's capitals as a name is written ("JOHN Q PUBLIC": "John Q Public").
fn title(s: &str) -> String {
    let mut up = true;
    s.chars()
        .map(|c| {
            let r = if up { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() };
            up = !c.is_alphanumeric() && c != '\'';
            r
        })
        .collect()
}

fn callook_record(v: &Value) -> Option<Record> {
    let g = |p: &str| at(v, p);
    let call = g("/current/callsign").to_ascii_uppercase();
    if call.is_empty() {
        return None;
    }
    let (first, last) =
        if g("/type") == "PERSON" { first_last(&title(&g("/name"))) } else { (String::new(), g("/name")) };
    // "NEWINGTON, CT 06111"
    let line2 = g("/address/line2");
    let (city, rest) = line2.rsplit_once(',').unwrap_or((&line2, ""));
    let (state, zip) = rest.trim().split_once(' ').unwrap_or((rest.trim(), ""));
    // "02/26/2031"
    let day = |p: &str| {
        let d = g(p);
        let f: Vec<&str> = d.split('/').collect();
        if let [m, d, y] = f[..] { format!("{y}-{m}-{d}") } else { String::new() }
    };
    let trustee = [g("/trustee/callsign"), title(&g("/trustee/name"))].join(" ").trim().to_string();
    Some(record(vec![
        ("call", call),
        ("fname", first),
        ("name", last),
        ("attn", title(g("/address/attn").trim_start_matches("ATTN:").trim())),
        ("addr1", title(&g("/address/line1"))),
        ("addr2", title(city.trim())),
        ("state", state.to_string()),
        ("zip", zip.trim().to_string()),
        ("country", "United States".into()),
        ("lat", g("/location/latitude")),
        ("lon", g("/location/longitude")),
        ("grid", g("/location/gridsquare")),
        ("class", title(&g("/current/operClass"))),
        ("efdate", day("/otherInfo/grantDate")),
        ("expdate", day("/otherInfo/expiryDate")),
        ("aliases", g("/previous/callsign")),
        ("trustee", trustee),
    ]))
}

/// The real requests: 10 s at most, no redirect followed.
fn http() -> Fetch {
    Arc::new(|a: &Ask| {
        let who = if a.url.starts_with(HAMQTH) { "HamQTH" } else { "callook.info" };
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .http_status_as_error(false)
            .max_redirects(0)
            .user_agent(concat!("hl2trx/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        let auth = format!("Bearer {}", a.bearer);
        let r = match &a.post {
            Some(v) => agent.post(&a.url).header("Content-Type", "application/json").send(v.to_string()),
            None if a.bearer.is_empty() => agent.get(&a.url).call(),
            None => agent.get(&a.url).header("Authorization", &auth).call(),
        };
        let mut r = r.map_err(|e| match e {
            ureq::Error::Timeout(_) => format!("{who} didn't answer in time"),
            ureq::Error::HostNotFound => format!("{who} not found (no DNS?)"),
            ureq::Error::ConnectionFailed => format!("couldn't connect to {who}"),
            ureq::Error::Io(io) => format!("couldn't reach {who} ({})", io.kind()),
            _ => format!("couldn't reach {who}"),
        })?;
        let status = r.status().as_u16();
        let body = r
            .body_mut()
            .with_config()
            .limit(256 << 10)
            .read_to_string()
            .map_err(|_| format!("{who}'s answer couldn't be read"))?;
        Ok((status, body))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HAM: &str = r#"{"callsign":"OK2CQR","nick":"Petr","name":"Petr Hlozek","qth":"Neratovice","dxcc":503,"country":"Czech Republic","continent":"EU","cq":15,"itu":28,"utcOffset":1.0,
"location":{"lat":50.253446,"lon":14.515041,"grid":"JO70GG"},"address":{"name":"Petr Hlozek","street":["17. listopadu 1065",""],"city":"Neratovice","zip":"27711","country":"Czech Republic","dxcc":503},
"region":{"district":"BME","usState":null,"usCounty":null,"oblast":null,"dok":null},"iota":null,"qsl":{"via":null,"bureau":true,"direct":true,"lotw":true,"eqsl":false},"email":"petr@example.com","birthYear":1982,"licensedSince":1998,
"links":{"web":"http://www.ok2cqr.com","facebook":null},"picture":"https://www.hamqth.com/userfiles/o/ok/ok2cqr/_header/header.jpg?ver=13","profile":"https://www.hamqth.com/ok2cqr"}"#;
    const CALLOOK_W1AW: &str = r#"{"status":"VALID","type":"CLUB","current":{"callsign":"W1AW","operClass":""},"previous":{"callsign":"","operClass":""},"trustee":{"callsign":"AF5ID","name":"WELLS, JOSHUA D"},"name":"ARRL HQ OPERATORS CLUB",
"address":{"line1":"225 MAIN ST","line2":"NEWINGTON, CT 06111","attn":"ATTN: JOSHUA D WELLS"},"location":{"latitude":"41.714707","longitude":"-72.728411","gridsquare":"FN31pr"},
"otherInfo":{"grantDate":"12/08/2020","expiryDate":"02/26/2031","lastActionDate":"10/16/2026","frn":"0004511143","ulsUrl":"x"}}"#;

    /// Fakes of all three: what each was asked, in order. QRZ.com knows G4ABC; HamQTH OK2CQR and K1ABC (its account
    /// "m9psy"/"secret"); callook W1AW and K1ABC. `qrz_down`: it can't be reached.
    #[derive(Default)]
    struct World {
        asked: Mutex<Vec<String>>,
        tokens: Mutex<usize>,
        qrz_down: Mutex<bool>,
        expire: Mutex<bool>,
        pictures: Mutex<Vec<String>>,
    }

    fn make(qrz_account: bool, hamqth: Option<&str>) -> (Lookup, Arc<World>, Arc<station::Db>) {
        let w = Arc::new(World::default());
        let db = Arc::new(station::Db::memory());
        let q = w.clone();
        let fetch_qrz: qrz::Fetch = Arc::new(move |p: &[(&str, &str)]| {
            if p[0].0 == "username" {
                return Ok("<a><Session><Key>K</Key></Session></a>".into());
            }
            let c = p.iter().find(|(k, _)| *k == "callsign").unwrap().1;
            q.asked.lock().push(format!("qrz {c}"));
            if *q.qrz_down.lock() {
                return Err("couldn't reach QRZ.com".into());
            }
            Ok(if c == "G4ABC" {
                "<a><Callsign><call>G4ABC</call><fname>Ann</fname></Callsign><Session><Key>K</Key></Session></a>".into()
            } else {
                format!("<a><Session><Key>K</Key><Error>Not found: {c}</Error></Session></a>")
            })
        });
        let h = w.clone();
        let fetch: Fetch = Arc::new(move |a: &Ask| {
            if let Some(c) = a.url.strip_prefix("https://callook.info/") {
                assert_eq!(a.bearer, "");
                let c = c.strip_suffix("/json").unwrap();
                h.asked.lock().push(format!("callook {c}"));
                return Ok((
                    200,
                    if ["W1AW", "K1ABC"].contains(&c) {
                        CALLOOK_W1AW.replace("W1AW", c)
                    } else {
                        r#"{"status":"INVALID"}"#.into()
                    },
                ));
            }
            let p = a.url.strip_prefix("https://www.hamqth.com/api/v2").unwrap();
            if p == "/login" {
                let v = a.post.as_ref().unwrap();
                h.asked.lock().push("hamqth login".into());
                if v["password"] != "secret" {
                    return Ok((401, r#"{"error":"Wrong password secret"}"#.into()));
                }
                *h.tokens.lock() += 1;
                return Ok((200, json!({ "token": format!("T{}", h.tokens.lock()), "expiresIn": 3600 }).to_string()));
            }
            let c = p.strip_prefix("/callbook/").unwrap().strip_suffix("?app=hl2trx").unwrap();
            h.asked.lock().push(format!("hamqth {c}"));
            if std::mem::take(&mut *h.expire.lock())
                || (a.bearer != format!("T{}", h.tokens.lock()) && a.bearer != "hqk_good")
            {
                return Ok((401, "{}".into()));
            }
            Ok(if ["OK2CQR", "K1ABC"].contains(&c) { (200, HAM.replace("OK2CQR", c)) } else { (404, "{}".into()) })
        });
        let i = w.clone();
        let image: qrz::FetchImage = Arc::new(move |u: &str| {
            i.pictures.lock().push(u.into());
            Ok((b"JPEG".to_vec(), "image/jpeg".into()))
        });
        let qz = Arc::new(Qrz::with(db.clone(), fetch_qrz, Arc::new(|_| Err("none".into()))));
        let l = Lookup::with(db.clone(), qz, fetch, image);
        if qrz_account {
            l.set_account("qrz", "m9psy", "pw");
        }
        if let Some(p) = hamqth {
            l.set_account("hamqth", "m9psy", p);
        }
        (l, w, db)
    }

    fn from(a: Result<Answer, String>) -> String {
        match a {
            Ok(Answer::Found(f)) => format!("{} {}", f.source, f.record["call"]),
            Ok(Answer::None(n)) => format!("none: {}", n.join(", ")),
            Err(e) => format!("error: {e}"),
        }
    }

    fn asked(w: &World) -> Vec<String> {
        std::mem::take(&mut *w.asked.lock())
    }

    #[test]
    fn each_asked_in_order_until_one_has_it() {
        let (l, w, _) = make(true, Some("secret"));
        assert_eq!(from(l.lookup("g4abc/p", false)), "qrz G4ABC");
        assert_eq!(asked(&w), ["qrz G4ABC"], "the others aren't asked");
        assert_eq!(from(l.lookup("OK2CQR", false)), "hamqth OK2CQR");
        assert_eq!(asked(&w), ["qrz OK2CQR", "hamqth login", "hamqth OK2CQR"]);
        assert_eq!(from(l.lookup("W1AW", false)), "callook W1AW");
        assert_eq!(asked(&w), ["qrz W1AW", "hamqth W1AW", "callook W1AW"], "one login");
        // kept, found or not: nothing asked again; a refresh asks them all
        assert_eq!(from(l.lookup("W1AW", false)), "callook W1AW");
        assert!(asked(&w).is_empty());
        assert_eq!(from(l.lookup("W1AW", true)), "callook W1AW");
        assert_eq!(asked(&w).len(), 3);
        // none has it: those that were asked, said (callook isn't asked for a call that's not the FCC's)
        assert_eq!(from(l.lookup("DL9ZZZ", false)), "none: QRZ.com, HamQTH");
        assert_eq!(asked(&w), ["qrz DL9ZZZ", "hamqth DL9ZZZ"]);
        assert_eq!(from(l.lookup("K9ZZZ", false)), "none: QRZ.com, HamQTH, callook.info");
        assert!(l.lookup("NOT A CALL", false).is_err());
    }

    #[test]
    fn the_operators_order_and_switches_kept_over_a_restart() {
        let (l, w, db) = make(true, Some("secret"));
        let p = |key: &str, on: bool| Place { key: key.into(), on };
        l.set_order(vec![p("callook", true), p("nonsense", true), p("hamqth", false), p("callook", false)]);
        let again = Lookup::with(db, l.qrz.clone(), l.fetch.clone(), l.fetch_image.clone());
        assert_eq!(*again.order.lock(), [p("callook", true), p("hamqth", false), p("qrz", true)]);
        assert_eq!(from(again.lookup("K1ABC", false)), "callook K1ABC");
        assert_eq!(from(again.lookup("OK2CQR", false)), "none: QRZ.com", "HamQTH is off");
        assert_eq!(asked(&w), ["callook K1ABC", "qrz OK2CQR"]);
        assert_eq!(again.account("hamqth"), ("m9psy".into(), true));
        assert!(!again.sources().to_string().contains("secret"));
    }

    #[test]
    fn one_that_cant_be_reached_gives_way_to_the_next() {
        let (l, w, _) = make(true, Some("secret"));
        *w.qrz_down.lock() = true;
        assert_eq!(from(l.lookup("OK2CQR", false)), "hamqth OK2CQR");
        // nobody found it, but one couldn't say: not "none"
        assert_eq!(from(l.lookup("DL9ZZZ", false)), "error: couldn't reach QRZ.com");
        *w.qrz_down.lock() = false;
        assert_eq!(from(l.lookup("DL9ZZZ", false)), "none: QRZ.com, HamQTH", "the failure wasn't kept");
    }

    #[test]
    fn with_no_account_us_calls_still() {
        let (l, w, _) = make(false, None);
        assert_eq!(from(l.lookup("W1AW", false)), "callook W1AW");
        assert!(from(l.lookup("G4ABC", false)).starts_with("error: callook.info has US calls only"));
        assert_eq!(asked(&w), ["callook W1AW"]);
        l.set_order(SOURCES.map(|k| Place { key: k.into(), on: k != "callook" }).into());
        assert!(from(l.lookup("W1AW", true)).starts_with("error: no source to look calls up with"));
    }

    #[test]
    fn a_hamqth_password_refused_isnt_tried_again() {
        let (l, w, _) = make(false, Some("wrong"));
        for _ in 0..3 {
            let e = from(l.lookup("OK2CQR", false));
            assert!(e.starts_with("error: HamQTH refused the user name") && !e.contains("wrong"), "{e}");
        }
        assert_eq!(asked(&w), ["hamqth login"], "once");
        assert!(l.test("hamqth", "", "").is_err());
        assert_eq!(l.test("hamqth", "", "secret").unwrap(), "signed in");
        assert!(l.lookup("OK2CQR", false).is_err(), "a test keeps nothing");
        assert!(l.test("hamqth", "g4abc", "").unwrap_err().contains("no user name"), "the kept password isn't theirs");
        l.set_account("hamqth", "m9psy", "secret");
        assert_eq!(from(l.lookup("OK2CQR", false)), "hamqth OK2CQR");
        // an ended session: one login more, and the call
        asked(&w);
        *w.expire.lock() = true;
        assert_eq!(from(l.lookup("OK2CQR", true)), "hamqth OK2CQR");
        assert_eq!(asked(&w), ["hamqth OK2CQR", "hamqth login", "hamqth OK2CQR"]);
        l.set_account("hamqth", "", "");
        assert_eq!(l.account("hamqth"), (String::new(), false));
    }

    #[test]
    fn a_hamqth_api_key_in_place_of_the_password() {
        let (l, w, _) = make(false, Some("hqk_good"));
        assert_eq!(from(l.lookup("OK2CQR", false)), "hamqth OK2CQR");
        assert_eq!(asked(&w), ["hamqth OK2CQR"], "no login");
        l.test("hamqth", "", "").unwrap();
        assert!(l.test("hamqth", "", "hqk_bad").unwrap_err().contains("refused the API key"));
        l.set_account("hamqth", "m9psy", "hqk_bad");
        asked(&w);
        for _ in 0..3 {
            assert!(l.lookup("OK2CQR", true).is_err());
        }
        assert_eq!(asked(&w).len(), 1, "a key refused isn't sent again");
    }

    #[test]
    fn records_in_the_pages_names() {
        let r = hamqth_record(&serde_json::from_str(HAM).unwrap()).unwrap();
        for (k, v) in [
            ("call", "OK2CQR"),
            ("fname", "Petr"),
            ("name", "Hlozek"),
            ("addr1", "17. listopadu 1065"),
            ("addr2", "Neratovice"),
            ("zip", "27711"),
            ("country", "Czech Republic"),
            ("dxcc", "503"),
            ("cqzone", "15"),
            ("ituzone", "28"),
            ("GMTOffset", "1"),
            ("grid", "JO70GG"),
            ("lat", "50.253446"),
            ("lotw", "1"),
            ("eqsl", "0"),
            ("mqsl", "1"),
            ("born", "1982"),
            ("url", "http://www.ok2cqr.com"),
        ] {
            assert_eq!(r.get(k).map(String::as_str), Some(v), "{k}");
        }
        assert!(!r.contains_key("nickname") && !r.contains_key("iota") && !r.contains_key("state"));
        // what a station hides, or never gave
        let r = hamqth_record(
            &json!({ "callsign": "ok1x", "nick": "Jan", "name": null, "address": null, "utcOffset": 5.5 }),
        )
        .unwrap();
        assert_eq!(r, record(vec![("call", "OK1X".into()), ("fname", "Jan".into()), ("GMTOffset", "5.5".into())]));
        assert!(hamqth_record(&json!([])).is_none());

        let r = callook_record(&serde_json::from_str(CALLOOK_W1AW).unwrap()).unwrap();
        for (k, v) in [
            ("call", "W1AW"),
            ("name", "ARRL HQ OPERATORS CLUB"),
            ("attn", "Joshua D Wells"),
            ("addr1", "225 Main St"),
            ("addr2", "Newington"),
            ("state", "CT"),
            ("zip", "06111"),
            ("grid", "FN31pr"),
            ("efdate", "2020-12-08"),
            ("expdate", "2031-02-26"),
            ("trustee", "AF5ID Wells, Joshua D"),
        ] {
            assert_eq!(r.get(k).map(String::as_str), Some(v), "{k}");
        }
        let p = callook_record(&json!({ "type": "PERSON", "current": { "callsign": "K1ABC", "operClass": "EXTRA" }, "previous": { "callsign": "KB1XYZ" }, "name": "JOHN Q O'PUBLIC", "address": { "line2": "SOMEWHERE" } })).unwrap();
        assert_eq!(
            (p["fname"].as_str(), p["name"].as_str(), p["class"].as_str(), p["aliases"].as_str()),
            ("John Q", "O'public", "Extra", "KB1XYZ")
        );
        assert_eq!(p["addr2"], "Somewhere");
    }

    #[test]
    fn answers_that_make_no_sense() {
        let db = Arc::new(station::Db::memory());
        let say = Arc::new(Mutex::new((200u16, String::new())));
        let s = say.clone();
        let fetch: Fetch =
            Arc::new(
                move |a: &Ask| {
                    if a.post.is_some() { Ok((200, r#"{"token":"T"}"#.into())) } else { Ok(s.lock().clone()) }
                },
            );
        let none: qrz::Fetch = Arc::new(|_| Err("not asked".into()));
        let img: qrz::FetchImage = Arc::new(|_| Err("none".into()));
        let l = Lookup::with(db.clone(), Arc::new(Qrz::with(db, none, img.clone())), fetch, img);
        l.set_account("hamqth", "m9psy", "secret");
        for (status, body) in [
            (200, ""),
            (200, "<html>"),
            (200, "[]"),
            (200, "{}"),
            (200, "{\"callsign\":null}"),
            (500, "{}"),
            (302, ""),
            (200, "{\"status\":\"UPDATING\"}"),
        ] {
            *say.lock() = (status, body.into());
            assert!(l.lookup("K1ABC", false).is_err(), "{status} {body}");
        }
        // callook answering for another call (one that has passed to someone else): not this call's
        *say.lock() = (200, CALLOOK_W1AW.into());
        l.set_account("hamqth", "", "");
        assert_eq!(from(l.lookup("W1AX", false)), "none: callook.info");
    }

    #[test]
    fn hamqths_picture_kept_with_its_record() {
        let (l, w, _) = make(false, Some("secret"));
        l.lookup("OK2CQR", false).unwrap();
        assert_eq!(l.image("hamqth", "ok2cqr/p"), Some((b"JPEG".to_vec(), "image/jpeg".into())));
        assert_eq!(l.image("callook", "OK2CQR"), None);
        assert_eq!(w.pictures.lock().len(), 1);
        // (only from HamQTH itself)
        let r = l.kept_or(0, "hamqth", "K1X", false, || {
            Ok(Some(record(vec![("image", "https://www.hamqth.com.evil.example/x.jpg".into())])))
        });
        assert_eq!((r.unwrap().unwrap().image.as_str(), w.pictures.lock().len()), ("", 1));
    }

    #[test]
    fn calls_the_fcc_gives() {
        for c in ["W1AW", "K1ABC", "N0A", "AA1A", "AL7XYZ", "KH6XX", "WB2ABC"] {
            assert!(us_call(c), "{c}");
        }
        for c in ["AM1A", "G4ABC", "W1", "K1ABCD", "3K1A", "KAB1A", "W12A", "", "é1A", "VE3ABC"] {
            assert!(!us_call(c), "{c}");
        }
    }
}
