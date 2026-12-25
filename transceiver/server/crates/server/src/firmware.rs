//! Gateware updates from the Radios window: the images of this repository's newest GitHub release (each checked
//! against the release's SHA256SUMS, as `hl2tool flash --latest` does) or a file of the user's, flashed with
//! `hl2::flash` (the tool's own steps) while the station leaves that radio alone. One update at a time.

use crate::App;
use hl2::flash::{self, Step};
use parking_lot::Mutex;
use serde::Serialize;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const REPO: &str = "madpsy/hermeslite2";
/// The image hl2trx needs (receive and transmit).
pub const RECOMMENDED: &str = "hl2b5up_kotx.rbf";
const LIST_FOR: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Image {
    pub name: String,
    pub size: u64,
    /// What it is, for the list.
    pub about: String,
    pub recommended: bool,
    /// The gateware version it reports (e.g. "74.202"), from the release's gateware.json; None: not listed there.
    pub version: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Release {
    pub tag: String,
    pub published: String,
    pub url: String,
    pub images: Vec<Image>,
    /// hl2trx's version in this release (the tag without its "v": the release script keeps them the same).
    pub app: String,
    /// All its files' names (`updates`).
    #[serde(skip)]
    pub files: Vec<String>,
}

/// The release's manifest of gateware versions.
pub const MANIFEST: &str = "gateware.json";

/// gateware.json: `{"images": [{"name": "hl2b5up_kotx.rbf", "version": "74.202", ...}, ...]}`; each image's version
/// set from it (an image it doesn't list keeps none).
pub fn apply_manifest(r: &mut Release, json: &str) -> Result<(), String> {
    let v: serde_json::Value =
        serde_json::from_str(json).map_err(|_| format!("the release's {MANIFEST} couldn't be read"))?;
    for e in v["images"].as_array().map(|a| a.as_slice()).unwrap_or_default() {
        let (Some(name), Some(ver)) = (e["name"].as_str(), e["version"].as_str()) else { continue };
        if parse_version(ver).is_none() {
            continue;
        }
        if let Some(i) = r.images.iter_mut().find(|i| i.name == name) {
            i.version = Some(ver.into());
        }
    }
    Ok(())
}

/// "74.202" as (74, 202).
pub fn parse_version(s: &str) -> Option<(u8, u8)> {
    let (a, b) = s.trim().split_once('.')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// What an image is, by its name.
pub fn about(name: &str) -> String {
    match name {
        "hl2b5up_kotx.rbf" => "Receive and transmit: the gateware hl2trx needs".into(),
        "hl2b5up_ko.rbf" => {
            "Receive only, 15 receivers and wideband (for radiod and other receivers): hl2trx can't use it".into()
        }
        "hl2b5up_cicrx.rbf" => "Stock Hermes-Lite 74.2, receive only: hl2trx can't use it".into(),
        n if n.contains("hl2b") => "A gateware image".into(),
        _ => "A file without a board in its name".into(),
    }
}

/// hl2tool's tag check: letters, digits, `.`, `-` and `_`.
fn tag_ok(t: &str) -> bool {
    !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')
}

/// GitHub's answer for a release: its tag and its .rbf images (names hl2tool would take).
pub fn parse_release(json: &str) -> Result<Release, String> {
    let v: serde_json::Value =
        serde_json::from_str(json).map_err(|_| "GitHub's answer couldn't be read".to_string())?;
    let tag = v["tag_name"].as_str().unwrap_or_default().to_string();
    if !tag_ok(&tag) {
        return Err("GitHub's newest release has no usable tag".into());
    }
    let assets = v["assets"].as_array().map(|a| a.as_slice()).unwrap_or_default();
    let mut images: Vec<Image> = assets
        .iter()
        .filter_map(|a| {
            let name = a["name"].as_str()?;
            flash::image_name_ok(name).then(|| Image {
                name: name.into(),
                size: a["size"].as_u64().unwrap_or(0),
                about: about(name),
                recommended: name == RECOMMENDED,
                version: None,
            })
        })
        .collect();
    images.sort_by(|a, b| b.recommended.cmp(&a.recommended).then(a.name.cmp(&b.name)));
    let app = tag.strip_prefix('v').unwrap_or(&tag).to_string();
    Ok(Release {
        tag,
        published: v["published_at"].as_str().unwrap_or_default().into(),
        url: v["html_url"].as_str().unwrap_or_default().into(),
        images,
        app,
        files: assets.iter().filter_map(|a| a["name"].as_str().map(String::from)).collect(),
    })
}

pub fn sha256_hex(data: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// A downloaded image against the release's SHA256SUMS (hl2tool's check): its SHA-256, or why it isn't flashed.
pub fn verify(sums: &str, name: &str, data: &[u8]) -> Result<String, String> {
    let want = flash::sums_entry(sums, name)
        .ok_or_else(|| format!("The release's SHA256SUMS has no entry for {name}: not flashing it."))?;
    let got = sha256_hex(data);
    if got != want {
        return Err(format!(
            "The downloaded {name} doesn't match the release's SHA256SUMS (got {got}, expected {want}): not flashing it."
        ));
    }
    Ok(got)
}

fn agent(secs: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(secs)))
        .user_agent(concat!("hl2trx/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

fn http_err(e: ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(c) => format!("GitHub answered HTTP {c}"),
        ureq::Error::Timeout(_) => "GitHub didn't answer in time".into(),
        ureq::Error::HostNotFound => "GitHub not found (no DNS?)".into(),
        ureq::Error::ConnectionFailed => "couldn't connect to GitHub".into(),
        _ => "couldn't reach GitHub".into(),
    }
}

fn fetch_release() -> Result<Release, String> {
    let mut r = agent(20)
        .get(&format!("https://api.github.com/repos/{REPO}/releases/latest"))
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(http_err)?;
    let json = r
        .body_mut()
        .with_config()
        .limit(4 << 20)
        .read_to_string()
        .map_err(|_| "GitHub's answer couldn't be read".to_string())?;
    let mut rel = parse_release(&json)?;
    // (a release without one, or one that can't be fetched: its images just carry no version)
    if json.contains(&format!("\"{MANIFEST}\"")) {
        match download(&rel.tag, MANIFEST, 1 << 16)
            .map(|d| String::from_utf8_lossy(&d).into_owned())
            .and_then(|m| apply_manifest(&mut rel, &m))
        {
            Ok(()) => {}
            Err(e) => tracing::warn!("gateware list: {e}"),
        }
    }
    Ok(rel)
}

fn download(tag: &str, name: &str, limit: u64) -> Result<Vec<u8>, String> {
    let url = format!("https://github.com/{REPO}/releases/download/{tag}/{name}");
    let mut r = agent(300).get(&url).call().map_err(|e| format!("couldn't download {name}: {}", http_err(e)))?;
    r.body_mut().with_config().limit(limit).read_to_vec().map_err(|_| format!("{name}: too big, or cut short"))
}

/// The newest release, kept a while (GitHub limits unsigned API calls to 60 an hour).
#[derive(Default)]
pub struct Firmware {
    list: Mutex<Option<(Instant, Release)>>,
    job: Mutex<Option<Job>>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Job {
    pub radio: u32,
    pub radio_name: String,
    pub image: String,
    /// "release v0.4.2" or "file".
    pub source: String,
    /// download, check, erase, program, restart, done, failed
    pub stage: String,
    pub done: usize,
    pub total: usize,
    pub warnings: Vec<String>,
    pub error: Option<String>,
    /// The radio's flash was changed (a failure then needs the power-cycle the message says).
    pub touched: bool,
    pub before: Option<String>,
    pub after: Option<String>,
    /// Where it came back, when that's a new address.
    pub moved_to: Option<String>,
    pub sha256: Option<String>,
    pub started_ms: i64,
    pub ended_ms: Option<i64>,
}

impl Job {
    fn running(&self) -> bool {
        self.ended_ms.is_none()
    }
}

pub enum Source {
    Release { tag: String, name: String },
    File { name: String, data: Vec<u8> },
}

impl Firmware {
    pub fn release(&self, refresh: bool) -> Result<Release, String> {
        if !refresh
            && let Some((at, r)) = self.list.lock().as_ref()
            && at.elapsed() < LIST_FOR
        {
            return Ok(r.clone());
        }
        let r = fetch_release()?;
        *self.list.lock() = Some((Instant::now(), r.clone()));
        Ok(r)
    }

    pub fn job(&self) -> Option<Job> {
        self.job.lock().clone()
    }

    fn set(&self, f: impl FnOnce(&mut Job)) {
        if let Some(j) = self.job.lock().as_mut() {
            f(j);
        }
    }

    fn fail(&self, e: String, touched: bool) {
        tracing::warn!("gateware update: {e}");
        self.set(|j| {
            (j.stage, j.error, j.touched, j.ended_ms) = ("failed".into(), Some(e), touched, Some(station::now_ms()));
        });
    }
}

fn version(major: u8, minor: u8) -> String {
    format!("{major}.{minor}")
}

/// Start an update (the page has asked the user). Refused while one runs, or for a radio that isn't there.
pub fn start(app: Arc<App>, radio: u32, src: Source, force: bool) -> Result<(), String> {
    let entry = app.station.radios().into_iter().find(|r| r.id == radio).ok_or("no such radio")?;
    // (asked again when it starts, after the download: this only spares a download that couldn't be used)
    if let Some(h) = entry.holder.as_ref().filter(|h| h.clients > 0) {
        return Err(format!("in use by {}: it must be released first", h.user));
    }
    let image = match &src {
        Source::Release { name, .. } | Source::File { name, .. } => name.clone(),
    };
    if let Source::Release { tag, name } = &src
        && (!tag_ok(tag) || !flash::image_name_ok(name))
    {
        return Err(format!("{name}: not a gateware image name"));
    }
    {
        let mut j = app.firmware.job.lock();
        if j.as_ref().is_some_and(|j| j.running()) {
            return Err("an update is already running: one radio at a time".into());
        }
        *j = Some(Job {
            radio,
            radio_name: entry.name.clone(),
            image: image.clone(),
            source: match &src {
                Source::Release { tag, .. } => format!("release {tag}"),
                Source::File { .. } => "file".into(),
            },
            stage: if matches!(src, Source::Release { .. }) { "download" } else { "check" }.into(),
            before: entry.gateware.map(|(a, b)| version(a, b)),
            started_ms: station::now_ms(),
            ..Default::default()
        });
    }
    tracing::info!("gateware update: {image} to {} ({})", entry.name, station::mac_string(&entry.mac));
    std::thread::Builder::new()
        .name("flash".into())
        .spawn(move || run(app, radio, src, force))
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// The station's hold on the radio ends however the update does.
struct Held<'a>(&'a station::Station, u32, Option<(Ipv4Addr, hl2::proto::Reply)>);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.0.end_flash(self.1, self.2.take());
    }
}

fn run(app: Arc<App>, radio: u32, src: Source, force: bool) {
    let fw = &app.firmware;
    // (what a release's image should come back reporting, from its gateware.json)
    let expected = match &src {
        Source::Release { tag, name } => fw
            .list
            .lock()
            .as_ref()
            .filter(|(_, r)| &r.tag == tag)
            .and_then(|(_, r)| r.images.iter().find(|i| &i.name == name)?.version.clone()),
        Source::File { .. } => None,
    };
    let (name, data) = match src {
        Source::File { name, data } => (name, data),
        Source::Release { tag, name } => {
            let got = download(&tag, "SHA256SUMS", 1 << 20).and_then(|s| {
                let d = download(&tag, &name, flash::MAX_IMAGE as u64 + 1)?;
                let sha = verify(&String::from_utf8_lossy(&s), &name, &d)?;
                Ok((d, sha))
            });
            match got {
                Ok((d, sha)) => {
                    fw.set(|j| j.sha256 = Some(sha));
                    (name, d)
                }
                Err(e) => return fw.fail(e, false),
            }
        }
    };
    if fw.job().is_some_and(|j| j.sha256.is_none()) {
        let sha = sha256_hex(&data);
        fw.set(|j| j.sha256 = Some(sha));
    }
    fw.set(|j| j.stage = "check".into());
    if let Err(e) = flash::check_rbf(&data, &name) {
        return fw.fail(e, false);
    }
    let target = match app.station.begin_flash(radio) {
        Ok(t) => t,
        Err(e) => return fw.fail(e, false),
    };
    let mut held = Held(&app.station, radio, None);
    if !target.clock_dependents.is_empty() {
        let w = format!(
            "{} takes its clock from this radio: it loses it while this one restarts.",
            target.clock_dependents.join(", ")
        );
        fw.set(|j| j.warnings.push(w));
    }
    let mut link = match flash::UdpLink::new() {
        Ok(l) => l,
        Err(e) => return fw.fail(format!("a socket: {e}"), false),
    };
    // (a hold just released: its stream may take a moment to stop)
    for _ in 0..10 {
        match flash::discover(&mut link, target.ip) {
            Some(r) if r.kind == flash::TYPE_RUNNING => std::thread::sleep(Duration::from_millis(300)),
            _ => break,
        }
    }
    let result = flash::flash(&mut link, target.ip, target.mac, &data, &name, force, &mut |s| {
        fw.set(|j| match s {
            Step::Checking => j.stage = "check".into(),
            Step::Erasing => j.stage = "erase".into(),
            Step::Programming { done, total } => (j.stage, j.done, j.total) = ("program".into(), done, total),
            Step::Restarting => j.stage = "restart".into(),
        })
    });
    match result {
        Ok(f) => {
            let a = &f.after;
            held.2 = Some((
                a.from,
                hl2::proto::Reply {
                    running: a.kind == flash::TYPE_RUNNING,
                    mac: a.mac,
                    gateware_major: a.gateware_major,
                    gateware_minor: a.gateware_minor,
                    radio_id: a.radio_id,
                    board_id: a.board_id,
                    receivers: a.receivers,
                    caps: a.caps,
                    response: 0,
                },
            ));
            tracing::info!(
                "gateware update: {name} flashed in {:.1} s; back at {} with {}",
                f.secs,
                a.from,
                version(a.gateware_major, a.gateware_minor)
            );
            let back = version(a.gateware_major, a.gateware_minor);
            if let Some(want) =
                expected.as_ref().filter(|w| parse_version(w) != Some((a.gateware_major, a.gateware_minor)))
            {
                tracing::warn!("gateware update: {name} should report {want}, the radio reports {back}");
                fw.set(|j| j.warnings.push(format!("It came back reporting gateware {back}, not the {want} that {name} is: power it off and on, and look again; if it still says {back}, flash it again.")));
            }
            fw.set(|j| {
                j.stage = "done".into();
                j.after = Some(version(a.gateware_major, a.gateware_minor));
                j.moved_to = (a.from != target.ip).then(|| a.from.to_string());
                j.warnings.extend(f.warning.clone());
                if f.astray > 0 {
                    j.warnings.push(format!(
                        "{} of its acknowledgements went to another host (something else on the network talked to the radio during the update): it went on without them, and the radio checks the image itself as it starts (a bad one starts its factory gateware instead).",
                        f.astray
                    ));
                }
                j.ended_ms = Some(station::now_ms());
            });
        }
        Err(e) => fw.fail(e.message, e.touched),
    }
    drop(held);
    // (the list brought up to date: the radio's new gateware, or where it is now)
    app.station.scan();
}

pub mod api {
    use super::Source;
    use crate::App;
    use crate::access::{self, Level};
    use axum::Json;
    use axum::extract::{ConnectInfo, Query, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Response};
    use serde::Deserialize;
    use std::net::SocketAddr;
    use std::sync::Arc;

    fn may(app: &App, peer: SocketAddr, h: &HeaderMap, change: bool) -> Result<(), Response> {
        if app.access.level(peer, h) < Level::Full {
            return Err((
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({ "error": "sign in to update a radio's gateware" })),
            )
                .into_response());
        }
        if change && !access::same_origin(h) {
            return Err(StatusCode::FORBIDDEN.into_response());
        }
        Ok(())
    }

    fn bad(code: StatusCode, e: impl Into<String>) -> Response {
        (code, Json(serde_json::json!({ "error": e.into() }))).into_response()
    }

    #[derive(Deserialize)]
    pub struct ListQ {
        #[serde(default)]
        refresh: bool,
    }

    /// The newest release's images, and the update running or last run.
    pub async fn get(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Query(q): Query<ListQ>,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, false) {
            return r;
        }
        let a = app.clone();
        let rel = tokio::task::spawn_blocking(move || a.firmware.release(q.refresh))
            .await
            .unwrap_or_else(|_| Err("the list failed".into()));
        let (release, error) = match rel {
            Ok(r) => (Some(r), None),
            Err(e) => (None, Some(e)),
        };
        Json(serde_json::json!({ "repo": super::REPO, "app": env!("CARGO_PKG_VERSION"), "release": release, "error": error, "job": app.firmware.job() })).into_response()
    }

    pub async fn job(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, false) {
            return r;
        }
        Json(serde_json::json!({ "job": app.firmware.job() })).into_response()
    }

    #[derive(Deserialize)]
    pub struct FlashReq {
        radio: u32,
        tag: String,
        image: String,
        #[serde(default)]
        force: bool,
    }

    /// Flash an image of the release (downloaded and checked first).
    pub async fn flash(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Json(r): Json<FlashReq>,
    ) -> Response {
        if let Err(e) = may(&app, peer, &h, true) {
            return e;
        }
        match super::start(app.clone(), r.radio, Source::Release { tag: r.tag, name: r.image }, r.force) {
            Ok(()) => Json(serde_json::json!({ "job": app.firmware.job() })).into_response(),
            Err(e) => bad(StatusCode::CONFLICT, e),
        }
    }

    #[derive(Deserialize)]
    pub struct FileQ {
        radio: u32,
        name: String,
        #[serde(default)]
        force: bool,
    }

    /// Flash a file of the user's (the body; its name says its board).
    pub async fn flash_file(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Query(q): Query<FileQ>,
        body: axum::body::Bytes,
    ) -> Response {
        if let Err(e) = may(&app, peer, &h, true) {
            return e;
        }
        if let Err(e) = hl2::flash::check_rbf(&body, &q.name) {
            return bad(StatusCode::BAD_REQUEST, e);
        }
        match super::start(app.clone(), q.radio, Source::File { name: q.name, data: body.to_vec() }, q.force) {
            Ok(()) => Json(serde_json::json!({ "job": app.firmware.job() })).into_response(),
            Err(e) => bad(StatusCode::CONFLICT, e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_is_right() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    }

    #[test]
    fn a_download_is_checked_against_the_sums() {
        let data = b"gateware".to_vec();
        let sha = sha256_hex(&data);
        let sums = format!("{}  other.rbf\n{sha}  hl2b5up_kotx.rbf\n", "0".repeat(64));
        assert_eq!(verify(&sums, "hl2b5up_kotx.rbf", &data), Ok(sha.clone()));
        assert!(verify(&sums, "hl2b5up_kotx.rbf", b"gatewarE").unwrap_err().contains("doesn't match"));
        assert!(verify(&sums, "hl2b5up_ko.rbf", &data).unwrap_err().contains("no entry for hl2b5up_ko.rbf"));
        assert!(verify(&sums.to_uppercase(), "hl2b5up_kotx.rbf", &data).is_err(), "names are exact");
    }

    #[test]
    fn a_release_lists_its_images_the_one_we_need_first() {
        let json = r#"{"tag_name":"v0.4.2","published_at":"2026-12-11T05:06:09Z","html_url":"https://github.com/madpsy/hermeslite2/releases/tag/v0.4.2",
            "assets":[{"name":"hl2b5up_cicrx.rbf","size":368011},{"name":"SHA256SUMS","size":900},{"name":"hl2b5up_ko.rbf","size":368011},
            {"name":"hl2b5up_kotx.rbf","size":368011},{"name":"hl2tool_amd64","size":1},{"name":"../evil.rbf","size":1}]}"#;
        let r = parse_release(json).unwrap();
        assert_eq!(r.tag, "v0.4.2");
        let names: Vec<&str> = r.images.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["hl2b5up_kotx.rbf", "hl2b5up_cicrx.rbf", "hl2b5up_ko.rbf"]);
        assert!(r.images[0].recommended && !r.images[1].recommended && r.images[0].size == 368011);
        assert!(parse_release(r#"{"tag_name":"v1/../x","assets":[]}"#).is_err());
        assert!(parse_release("not json").is_err());
        assert_eq!(r.app, "0.4.2");
        assert!(r.images.iter().all(|i| i.version.is_none()));
    }

    #[test]
    fn the_manifest_gives_the_images_their_versions() {
        let mut r = parse_release(r#"{"tag_name":"v0.5.2","assets":[{"name":"hl2b5up_kotx.rbf","size":1},{"name":"hl2b5up_ko.rbf","size":1}]}"#).unwrap();
        let m = r#"{"images":[{"name":"hl2b5up_kotx.rbf","version":"74.202","sha256":"ab","seed":7},
            {"name":"hl2b5up_ko.rbf","version":"seventy"},{"name":"hl2b5up_other.rbf","version":"74.9"}]}"#;
        apply_manifest(&mut r, m).unwrap();
        assert_eq!(r.images[0].version.as_deref(), Some("74.202"));
        assert_eq!(r.images[1].version, None, "a version that isn't one is ignored");
        assert!(apply_manifest(&mut r, "{").is_err());
        assert_eq!(parse_version("74.202"), Some((74, 202)));
        assert_eq!(parse_version("74.2"), Some((74, 2)));
        assert_eq!(parse_version("74"), None);
        assert_eq!(parse_version("74.300"), None);
    }
}
