//! Local REST API + the embedded React UI.

use crate::manager::{AddInput, Shared};
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, StatusCode, Uri};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use include_dir::{include_dir, Dir};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The built React UI is compiled into the binary: one file to ship.
pub static WEB: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/../web/dist");

pub fn router(shared: Arc<Shared>) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/state", get(state))
        .route("/api/system", get(system))
        .route("/api/downloads", get(list_downloads).post(create_download))
        .route("/api/downloads/actions", post(bulk_action))
        .route("/api/downloads/:id", get(get_download).delete(delete_download))
        .route("/api/downloads/:id/action", post(download_action))
        .route("/api/settings", get(get_settings).patch(patch_settings))
        .route("/api/browse", get(browse))
        .route("/api/open", post(open_path))
        .route("/api/events", get(events))
        .fallback(get(static_file))
        .with_state(shared)
}

// --------------------------------------------------------------------- errors

pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, message)
    }

    fn from_message(message: String) -> Self {
        Self::new(StatusCode::CONFLICT, message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

// ------------------------------------------------------------------- handlers

async fn health() -> Json<Value> {
    Json(json!({
        "ok": true,
        "name": "GetWort",
        "version": env!("CARGO_PKG_VERSION"),
        "engine": "rust",
    }))
}

async fn state(State(shared): State<Arc<Shared>>) -> Json<Value> {
    Json(json!({
        "downloads": shared.list(),
        "settings": shared.settings(),
        "system": shared.system(),
        "stats": shared.stats(),
    }))
}

async fn system(State(shared): State<Arc<Shared>>) -> Json<Value> {
    Json(json!(shared.system()))
}

async fn list_downloads(State(shared): State<Arc<Shared>>) -> Json<Value> {
    Json(json!({ "downloads": shared.list(), "stats": shared.stats() }))
}

async fn get_download(
    State(shared): State<Arc<Shared>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    shared
        .get(&id)
        .map(|download| Json(json!(download)))
        .ok_or_else(|| ApiError::not_found("Download not found"))
}

async fn create_download(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let urls: Vec<String> = if let Some(list) = body.get("urls").and_then(|value| value.as_array()) {
        list.iter()
            .filter_map(|value| value.as_str())
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .collect()
    } else if let Some(url) = body.get("url").and_then(|value| value.as_str()) {
        vec![url.trim().to_string()]
    } else {
        Vec::new()
    };

    if urls.is_empty() {
        return Err(ApiError::bad_request("Paste a link to download"));
    }

    let dir = body
        .get("dir")
        .and_then(|value| value.as_str())
        .map(|value| value.to_string());
    let file_name = body
        .get("fileName")
        .and_then(|value| value.as_str())
        .map(|value| value.to_string());
    let connections = body
        .get("connections")
        .and_then(|value| value.as_u64())
        .map(|value| value as u32);
    let checksum = body
        .get("checksum")
        .and_then(|value| value.as_str())
        .map(|value| value.to_string());
    let checksum_type = body
        .get("checksumType")
        .and_then(|value| value.as_str())
        .map(|value| value.to_string());
    let headers = body.get("headers").and_then(|value| value.as_object()).map(|map| {
        map.iter()
            .filter_map(|(key, value)| value.as_str().map(|text| (key.clone(), text.to_string())))
            .collect::<HashMap<String, String>>()
    });
    let start = body
        .get("start")
        .and_then(|value| value.as_bool())
        .unwrap_or(true);
    let mirrors: Vec<String> = body
        .get("mirrors")
        .and_then(|value| value.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|value| value.as_str())
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let priority = body
        .get("priority")
        .and_then(|value| value.as_u64())
        .map(|value| value as u8);
    let limit = body.get("limit").and_then(|value| value.as_u64());
    let max_retries = body
        .get("maxRetries")
        .and_then(|value| value.as_u64())
        .map(|value| value as u32);

    let mut added: Vec<Value> = Vec::new();
    let mut errors: Vec<Value> = Vec::new();
    let mut first_error: Option<String> = None;

    for (index, url) in urls.iter().enumerate() {
        let input = AddInput {
            url: url.clone(),
            mirrors: mirrors.clone(),
            priority,
            limit,
            max_retries,
            dir: dir.clone(),
            file_name: if index == 0 { file_name.clone() } else { None },
            connections,
            checksum: checksum.clone(),
            checksum_type: checksum_type.clone(),
            headers: headers.clone(),
            start,
        };
        match shared.add(input) {
            Ok(download) => added.push(json!(download)),
            Err(error) => {
                if first_error.is_none() {
                    first_error = Some(error.clone());
                }
                errors.push(json!({ "url": url, "error": error }));
            }
        }
    }

    if added.is_empty() {
        return Err(ApiError::bad_request(
            first_error.unwrap_or_else(|| "Could not add the download".to_string()),
        ));
    }

    Ok(Json(json!({
        "added": added,
        "errors": errors,
        "downloads": shared.list(),
    })))
}

async fn delete_download(
    State(shared): State<Arc<Shared>>,
    AxumPath(id): AxumPath<String>,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let delete_file = matches!(
        params.get("file").map(|value| value.as_str()),
        Some("1") | Some("true")
    );
    shared
        .remove(&id, delete_file)
        .map_err(ApiError::from_message)?;
    Ok(Json(json!({ "ok": true, "downloads": shared.list() })))
}

async fn download_action(
    State(shared): State<Arc<Shared>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let action = body
        .get("action")
        .and_then(|value| value.as_str())
        .unwrap_or_default();

    let download = match action {
        "pause" => Some(shared.pause(&id).map_err(ApiError::from_message)?),
        "resume" => Some(shared.resume(&id).map_err(ApiError::from_message)?),
        "retry" => Some(shared.retry(&id).map_err(ApiError::from_message)?),
        "start" => Some(shared.start_now(&id).map_err(ApiError::from_message)?),
        "priority" => {
            let value = body
                .get("value")
                .and_then(|value| value.as_u64())
                .unwrap_or(1) as u8;
            Some(shared.set_priority(&id, value).map_err(ApiError::from_message)?)
        }
        "limit" => {
            let value = body
                .get("value")
                .and_then(|value| value.as_u64())
                .unwrap_or(0);
            Some(shared.set_limit(&id, value).map_err(ApiError::from_message)?)
        }
        "cancel" => {
            shared.remove(&id, false).map_err(ApiError::from_message)?;
            None
        }
        "open" => {
            shared.open_item(&id).map_err(ApiError::from_message)?;
            None
        }
        "reveal" => {
            shared.reveal_item(&id).map_err(ApiError::from_message)?;
            None
        }
        other => {
            return Err(ApiError::bad_request(format!(
                "Unknown action '{other}'"
            )))
        }
    };

    Ok(Json(json!({ "ok": true, "download": download })))
}

async fn bulk_action(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    match body.get("action").and_then(|value| value.as_str()) {
        Some("pause-all") => shared.pause_all(),
        Some("resume-all") => shared.resume_all(),
        Some("clear-completed") => shared.clear_completed(),
        _ => return Err(ApiError::bad_request("Unknown bulk action")),
    }
    Ok(Json(json!({ "ok": true, "downloads": shared.list() })))
}

async fn get_settings(State(shared): State<Arc<Shared>>) -> Json<Value> {
    Json(json!(shared.settings()))
}

async fn patch_settings(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Json<Value> {
    let settings = shared.update_settings(&body);
    Json(json!({ "settings": settings, "system": shared.system() }))
}

async fn browse(
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let target = params
        .get("path")
        .cloned()
        .unwrap_or_default()
        .trim()
        .to_string();

    if target.is_empty() {
        #[cfg(windows)]
        {
            let mut drives: Vec<Value> = Vec::new();
            for letter in 'A'..='Z' {
                let path = format!("{letter}:\\");
                if Path::new(&path).exists() {
                    drives.push(json!({ "name": path.clone(), "path": path }));
                }
            }
            return Ok(Json(json!({ "path": "", "parent": null, "dirs": drives })));
        }
        #[cfg(not(windows))]
        {
            let root = std::env::var("HOME").unwrap_or_else(|_| "/".to_string());
            return Ok(Json(json!({
                "path": root.clone(),
                "parent": "/",
                "dirs": list_dirs(Path::new(&root)),
            })));
        }
    }

    let path = PathBuf::from(&target);
    if !path.is_dir() {
        return Err(ApiError::not_found("Folder not found"));
    }
    let parent = path
        .parent()
        .map(|parent| parent.to_string_lossy().to_string());
    Ok(Json(json!({
        "path": path.to_string_lossy(),
        "parent": parent,
        "dirs": list_dirs(&path),
    })))
}

fn list_dirs(path: &Path) -> Vec<Value> {
    let mut dirs: Vec<Value> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with('.') {
                    continue;
                }
                dirs.push(json!({ "name": name, "path": entry.path().to_string_lossy() }));
            }
        }
    }
    dirs.sort_by(|a, b| {
        let left = a.get("name").and_then(|value| value.as_str()).unwrap_or("");
        let right = b.get("name").and_then(|value| value.as_str()).unwrap_or("");
        left.to_lowercase().cmp(&right.to_lowercase())
    });
    dirs.truncate(500);
    dirs
}

async fn open_path(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    match body.get("target").and_then(|value| value.as_str()) {
        Some("downloads") => {
            let dir = shared.settings().download_dir;
            let _ = std::fs::create_dir_all(&dir);
            crate::manager::open_external(&dir);
        }
        Some("data") => {
            let dir = shared.data_dir.to_string_lossy().to_string();
            crate::manager::open_external(&dir);
        }
        Some("folder") => {
            if let Some(path) = body.get("path").and_then(|value| value.as_str()) {
                crate::manager::open_external(path);
            }
        }
        _ => return Err(ApiError::bad_request("Unknown target")),
    }
    Ok(Json(json!({ "ok": true })))
}

async fn events(
    State(shared): State<Arc<Shared>>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let receiver = shared.events.subscribe();
    let hello = json!({
        "type": "hello",
        "downloads": shared.list(),
        "settings": shared.settings(),
        "system": shared.system(),
        "stats": shared.stats(),
    })
    .to_string();

    let first = futures_util::stream::once(async move {
        Ok::<Event, Infallible>(Event::default().data(hello))
    });

    let updates = futures_util::stream::unfold(receiver, |mut receiver| async move {
        match receiver.recv().await {
            Ok(message) => Some((
                Ok::<Event, Infallible>(Event::default().data(message)),
                receiver,
            )),
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => Some((
                Ok(Event::default().comment("lagged")),
                receiver,
            )),
            Err(_) => None,
        }
    });

    Sse::new(first.chain(updates)).keep_alive(KeepAlive::default())
}

// --------------------------------------------------------------- static files

async fn static_file(uri: Uri) -> Response {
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

fn mime_for(path: &str) -> &'static str {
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
