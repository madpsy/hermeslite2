//! The web client, built into the binary (transceiver/web/dist at build time), so a release is one file. `--web <dir>`
//! serves a directory instead (development).

use axum::body::Body;
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use rust_embed::Embed;

#[derive(Embed)]
#[folder = "../../../web/dist"]
#[allow_missing = true]
#[exclude = "*.map"]
struct Client;

/// Whether the build had the client (it is built first: `npm run build` in transceiver/web).
pub fn embedded() -> bool {
    Client::get("index.html").is_some()
}

/// One of the client's files (`cty/cty.dat`): from `dir` if the client is served from one (--web), else the one
/// built in.
pub fn asset(dir: Option<&std::path::Path>, path: &str) -> Option<Vec<u8>> {
    match dir {
        Some(d) => std::fs::read(d.join(path)).ok(),
        None => Client::get(path).map(|f| f.data.into_owned()),
    }
}

/// The folder the client is served from (--web), if it is.
static DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

pub fn serve_from(dir: &std::path::Path) {
    let _ = DIR.set(dir.to_path_buf());
}

/// Which build of the page is served: its index.html's module script ("/assets/index-BiAdzixy.js", a new name for
/// each build that changes it). A page compares it with its own, to say the server has a newer one. None without a
/// built page (`npm run dev` serves its own).
pub fn build() -> Option<String> {
    let html = asset(DIR.get().map(|d| d.as_path()), "index.html")?;
    build_of(&String::from_utf8_lossy(&html))
}

fn build_of(html: &str) -> Option<String> {
    let tag =
        html.split("<script").skip(1).find(|t| t.split('>').next().is_some_and(|a| a.contains("type=\"module\"")))?;
    let attrs = tag.split('>').next()?;
    let src = attrs.split("src=\"").nth(1)?.split('"').next()?;
    (!src.is_empty()).then(|| src.to_string())
}

#[cfg(test)]
mod build_tests {
    #[test]
    fn the_pages_build_is_its_module_script() {
        let html = r#"<!doctype html><head><script>var x=1</script><script type="module" crossorigin src="/assets/index-BiAdzixy.js"></script></head>"#;
        assert_eq!(super::build_of(html).as_deref(), Some("/assets/index-BiAdzixy.js"));
        assert_eq!(super::build_of("<html><script src=\"/a.js\"></script></html>"), None);
        assert_eq!(super::build_of(""), None);
    }
}

/// On every answer: the page cross-origin isolated (by a browser that has it, on https or localhost), which is what lets
/// it have WebAssembly threads (the speech recogniser's, web/whisper/). What comes from elsewhere (the maps' tiles) is
/// asked for without credentials, and the windows the page opens are the same origin's, so nothing else changes.
pub async fn isolated(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let mut r = next.run(req).await;
    for (k, v) in [("cross-origin-opener-policy", "same-origin"), ("cross-origin-embedder-policy", "credentialless")] {
        r.headers_mut().insert(k, header::HeaderValue::from_static(v));
    }
    r
}

pub async fn serve(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let (file, name) = match Client::get(path) {
        Some(f) if !path.is_empty() => (f, path),
        // The client is one page: anything else is it.
        _ => match Client::get("index.html") {
            Some(f) => (f, "index.html"),
            None => {
                return (
                    StatusCode::NOT_FOUND,
                    "this build has no web client: build transceiver/web first, or pass --web",
                )
                    .into_response();
            }
        },
    };
    let mime = mime_guess::from_path(name).first_or_octet_stream();
    // Vite's assets carry a content hash in their names, and a file asked for with ?v= its version: they never change.
    // The page itself must be fetched fresh.
    let versioned = name == path && uri.query().is_some_and(|q| q.starts_with("v="));
    let cache =
        if name.starts_with("assets/") || versioned { "public, max-age=31536000, immutable" } else { "no-cache" };
    Response::builder()
        .header(header::CONTENT_TYPE, mime.as_ref())
        .header(header::CACHE_CONTROL, cache)
        .header(
            header::ETAG,
            format!(
                "\"{}\"",
                file.metadata.sha256_hash().iter().take(8).map(|b| format!("{b:02x}")).collect::<String>()
            ),
        )
        .body(match file.data {
            // (built in: sent from where it is)
            std::borrow::Cow::Borrowed(b) => Body::from(axum::body::Bytes::from_static(b)),
            std::borrow::Cow::Owned(b) => Body::from(b),
        })
        .unwrap()
}
