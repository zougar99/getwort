//! The built React UI, compiled into the binary.
//!
//! `web/dist` is embedded with `include_dir!`, so the engine ships as one file and
//! serves the same assets in every desktop, CLI and LAN deployment. Paths are
//! resolved against the embedded directory only; nothing here can read the disk.

use crate::api::prelude::*;
use include_dir::{include_dir, Dir};

// --------------------------------------------------------------- static files

pub(crate) async fn static_file(uri: Uri) -> Response {
    let requested = uri.path().trim_start_matches('/');

    // Unknown API routes are errors, not the UI shell.
    if requested.starts_with("api/") {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Unknown endpoint" })),
        )
            .into_response();
    }

    let requested = if requested.is_empty() {
        "index.html"
    } else {
        requested
    };

    let file = WEB
        .get_file(requested)
        .or_else(|| WEB.get_file("index.html"));

    let Some(file) = file else {
        return (StatusCode::NOT_FOUND, "The UI was not bundled — run `npm --prefix web run build`").into_response();
    };

    let content_type = mime_for(requested);
    let mut response = Response::new(axum::body::Body::from(file.contents()));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static(content_type),
    );
    if requested.starts_with("assets/") {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("public, max-age=31536000, immutable"),
        );
    }
    response
}

pub(crate) fn mime_for(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or_default() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "txt" => "text/plain; charset=utf-8",
        "webmanifest" => "application/manifest+json",
        _ => "application/octet-stream",
    }
}

/// The built React UI is compiled into the binary: one file to ship.
pub static WEB: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/../web/dist");
