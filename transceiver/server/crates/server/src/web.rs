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

pub async fn serve(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let (file, name) = match Client::get(path) {
        Some(f) if !path.is_empty() => (f, path),
        // The client is one page: anything else is it.
        _ => match Client::get("index.html") {
            Some(f) => (f, "index.html"),
            None => return (StatusCode::NOT_FOUND, "this build has no web client: build transceiver/web first, or pass --web").into_response(),
        },
    };
    let mime = mime_guess::from_path(name).first_or_octet_stream();
    // Vite's assets carry a content hash in their names: they never change. The page itself must be fetched fresh.
    let cache = if name.starts_with("assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
    Response::builder()
        .header(header::CONTENT_TYPE, mime.as_ref())
        .header(header::CACHE_CONTROL, cache)
        .header(header::ETAG, format!("\"{}\"", file.metadata.sha256_hash().iter().take(8).map(|b| format!("{b:02x}")).collect::<String>()))
        .body(Body::from(file.data.into_owned()))
        .unwrap()
}
