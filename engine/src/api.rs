//! Local REST API + the embedded React UI.

use crate::manager::{AddInput, Shared};
use axum::body::Body;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, Method, Request, StatusCode, Uri};
use axum::middleware::Next;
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
        .route("/api/pair", post(pair))
        .route("/api/state", get(state))
        .route("/api/system", get(system))
        .route("/api/downloads", get(list_downloads).post(create_download))
        .route("/api/downloads/actions", post(bulk_action))
        .route("/api/downloads/export", get(export_downloads))
        .route("/api/downloads/import", post(import_downloads))
        .route("/api/stats", get(stats))
        .route("/api/logs", get(logs))
        .route("/api/history", get(list_history).delete(clear_history))
        .route("/api/stats/daily", get(daily_stats))
        .route("/api/webhook/test", post(test_webhook))
        .route("/api/hosts", get(list_hosts))
        .route("/api/hosts/forget", post(forget_host))
        .route("/api/hf", get(hf_files))
        .route("/api/hf/add", post(hf_add))
        .route("/api/video", get(video_probe))
        .route("/api/video/add", post(video_add))
        .route("/api/mission", get(mission))
        .route("/api/dna", get(list_dna))
        .route("/api/dna/verify", post(verify_dna))
        .route("/api/pipelines", get(list_pipelines))
        .route("/api/pipelines/run", post(run_pipeline))
        .route("/api/pipelines/runs", get(list_runs))
        .route("/api/native", get(native_status))
        .route("/api/native/install", post(native_install))
        .route("/api/native/repair", post(native_repair))
        .route("/api/update", get(check_update))
        .route("/api/tools/hash", post(tool_hash))
        .route("/api/tools/mux", post(tool_mux))
        .route("/api/lan", get(lan_status))
        .route("/api/lan/start", post(lan_start))
        .route("/api/lan/stop", post(lan_stop))
        .route("/api/lan/send", post(lan_send))
        .route("/api/torrent", get(torrent_status).post(torrent_start).delete(torrent_stop))
        .route("/api/tools/check", post(tool_check))
        .route("/api/tools/cleanup", post(tool_cleanup))
        .route("/api/turbo", post(set_turbo))
        .route("/api/watchers/check", post(check_watchers))
        .route("/api/downloads/:id", get(get_download).delete(delete_download))
        .route("/api/downloads/:id/action", post(download_action))
        .route("/api/downloads/:id/target", post(set_download_target))
        // "Click a link": create it paused and hand back everything a save
        // dialog needs (real size, range support, MIME, free space).
        .route("/api/capture", post(capture_download))
        .route("/api/settings", get(get_settings).patch(patch_settings))
        .route("/api/browse", get(browse))
        .route("/api/space", get(folder_space))
        .route("/api/open", post(open_path))
        .route("/api/events", get(events))
        .fallback(get(static_file))
        .with_state(shared.clone())
        // Optional bearer token (Settings → Security). Off by default; when it
        // is on, `/api/health` and the static UI stay reachable.
        .layer(axum::middleware::from_fn_with_state(
            shared.clone(),
            require_token,
        ))
        // Browser-extension origins only: a normal web page still cannot poke
        // the API.
        .layer(axum::middleware::from_fn(allow_extensions))
        // Added last on purpose: the last `.layer()` is the outermost one, so
        // this runs before any routing, any CORS and any token check. A request
        // addressed to somebody else's hostname never reaches a handler.
        .layer(axum::middleware::from_fn_with_state(
            shared.clone(),
            require_local_authority,
        ))
}

/// Host / Origin gate — audit finding S2 (Stage 2A), step P1.
///
/// The engine answers on loopback, and until this existed it never asked *who*
/// the request was addressed to. A page on `evil.example` that resolves its own
/// name to `127.0.0.1` (DNS rebinding) arrives with `Host: evil.example`, which
/// no browser lets a script forge — so refusing a foreign authority kills the
/// drive-by path without needing a token to be set. That is why this gate ships
/// before any default changes: it protects an engine that is still open (S1).
///
/// Deliberately *not* a full CSRF story: a page that fetches `http://127.0.0.1:PORT`
/// literally sends `Host: 127.0.0.1`, which is this engine's own address. It is
/// refused for any request that also carries a foreign `Origin`, and the
/// response is unreadable cross-origin (no CORS grant), but a blind write from
/// such a page is only fully closed by P7 (token on by default).
async fn require_local_authority(
    State(shared): State<Arc<Shared>>,
    request: Request<Body>,
    next: Next,
) -> Response {
    let allow_lan = shared.settings().allow_lan;

    if let Some(host) = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
    {
        if !authority_ok(host, allow_lan) {
            shared.log("warn", format!("refused request for host {host}"));
            return refuse("Host");
        }
    }

    if let Some(origin) = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
    {
        if !origin_ok(origin, allow_lan) {
            shared.log("warn", format!("refused request from origin {origin}"));
            return refuse("Origin");
        }
    }

    next.run(request).await
}

fn refuse(what: &str) -> Response {
    let mut response = Json(json!({
        "error": format!("{what} is not this engine's address"),
    }))
    .into_response();
    *response.status_mut() = StatusCode::FORBIDDEN;
    response
}

/// The host part of a `Host` header: `localhost:8080` → `localhost`,
/// `[::1]:8080` → `::1`, `127.0.0.1` → `127.0.0.1`.
fn host_part(authority: &str) -> &str {
    let authority = authority.trim();
    if let Some(rest) = authority.strip_prefix('[') {
        return rest.split(']').next().unwrap_or("");
    }
    // A bare IPv6 literal (`::1`) has several colons and no port to strip.
    if authority.matches(':').count() > 1 {
        return authority;
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => host,
        _ => authority,
    }
}

fn is_loopback_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("localhost") || name == "127.0.0.1" || name == "::1"
}

/// A private or link-local literal: the addresses `allowLan` actually exposes
/// the engine on. Kept separate from the rebinding check because a hostname is
/// never one of these, and rebinding needs a hostname.
fn is_private_literal(name: &str) -> bool {
    match name.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(v4)) => {
            v4.is_private() || v4.is_loopback() || v4.is_link_local()
        }
        Ok(std::net::IpAddr::V6(v6)) => {
            // fc00::/7 is the IPv6 unique-local block; std has no helper for it.
            v6.is_loopback() || (v6.octets()[0] & 0xfe) == 0xfc
        }
        Err(_) => false,
    }
}

fn authority_ok(host: &str, allow_lan: bool) -> bool {
    let name = host_part(host);
    if is_loopback_name(name) {
        return true;
    }
    // LAN mode is opt-in and already gated on TLS by decision O-2; until then a
    // peer reaching the engine by IP has to be allowed by literal, not by name.
    allow_lan && is_private_literal(name)
}

fn origin_ok(origin: &str, allow_lan: bool) -> bool {
    let origin = origin.trim();
    if origin.is_empty() {
        return true;
    }
    // The extension itself. Browsers set this; a web page cannot fake it.
    if origin.starts_with("chrome-extension://")
        || origin.starts_with("moz-extension://")
        || origin.starts_with("safari-web-extension://")
    {
        return true;
    }
    // The Tauri shell: it loads the UI from the engine's own URL, and on Windows
    // the custom protocol origin is `tauri.localhost`.
    if origin == "tauri://localhost"
        || origin == "http://tauri.localhost"
        || origin == "https://tauri.localhost"
    {
        return true;
    }
    // Same-origin fetches from the desktop UI.
    if let Some(rest) = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
    {
        let name = host_part(rest.split('/').next().unwrap_or(""));
        if is_loopback_name(name) {
            return true;
        }
        if allow_lan && is_private_literal(name) {
            return true;
        }
    }
    false
}

async fn allow_extensions(request: Request<Body>, next: Next) -> Response {
    let origin = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    let allowed = origin.starts_with("chrome-extension://")
        || origin.starts_with("moz-extension://")
        || origin.starts_with("safari-web-extension://");

    if allowed && request.method() == Method::OPTIONS {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::NO_CONTENT;
        apply_cors(response.headers_mut(), &origin);
        return response;
    }

    let mut response = next.run(request).await;
    if allowed {
        apply_cors(response.headers_mut(), &origin);
    }
    response
}

fn apply_cors(headers: &mut axum::http::HeaderMap, origin: &str) {
    let Ok(origin) = origin.parse() else {
        return;
    };
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        header::HeaderValue::from_static("GET, POST, PATCH, DELETE, OPTIONS"),
    );
    // `authorization` has to be listed: the extension sends the paired token as
    // `Authorization: Bearer …`, which is not a CORS-safelisted header, so the
    // browser preflight asks for it. Omitting it made every call fail with a
    // CORS error the moment a token was set in Settings -> Security.
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        header::HeaderValue::from_static("content-type, authorization"),
    );
    headers.insert(
        header::ACCESS_CONTROL_MAX_AGE,
        header::HeaderValue::from_static("600"),
    );
}

// --------------------------------------------------------------------- errors

#[derive(Debug)]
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

async fn health(State(shared): State<Arc<Shared>>) -> Json<Value> {
    let settings = shared.settings();
    Json(json!({
        "ok": true,
        "app": "getwort",
        "name": "GetWort",
        "version": env!("CARGO_PKG_VERSION"),
        "engine": "rust",
        "desktop": shared.desktop,
        // Lets the extension tell a paired engine from a locked one.
        "tokenRequired": !settings.api_token.trim().is_empty(),
        // Whether POST /api/pair is worth trying. The code itself never leaves the
        // app: an unauthenticated caller could otherwise pair from the LAN.
        "pairing": !settings.pairing_code.trim().is_empty()
            && !crate::manager::pairing_expired(settings.pairing_expires_at, crate::util::now_ms()),
        // Seconds left on the window, 0 when none is open. Additive: an older
        // client ignores it, the extension uses it to stop guessing.
        "pairingExpiresIn": pairing_seconds_left(settings.pairing_expires_at, crate::util::now_ms()),
        // Prism's `hello`: the one setting the client cannot guess because the
        // app owns it. Without this the "ask where to save" toggle in the app
        // changed nothing in the extension, which kept its own copy.
        "capture": {
            "askWhereToSave": settings.ask_where_to_save,
        },
    }))
}

/// Trade the pairing code for the API token.
///
/// The extension finds the engine by scanning ports; this is what proves it is
/// *our* engine and not something else listening on a loopback port. When no
/// token exists yet, pairing creates one — from then on the engine expects it.
async fn pair(State(shared): State<Arc<Shared>>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let offered = body
        .get("code")
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    let offered = crate::manager::normalise_pairing_code(offered);
    let now = crate::util::now_ms();

    // Guessing is answered before the comparison, not after it: 40 bits with no
    // limit was the audit's S4, and a 429 says "come back later" without telling
    // the caller whether the guess was close.
    if !shared.note_pair_attempt(now) {
        shared.log("warn", "pairing rejected: too many attempts".to_string());
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many wrong pairing codes. Wait ten minutes, or generate a new code under Settings → Browser integration.",
        ));
    }
    if offered.is_empty() {
        return Err(ApiError::bad_request("Send the pairing code"));
    }

    let settings = shared.settings();
    if crate::manager::pairing_expired(settings.pairing_expires_at, now) {
        shared.log("warn", "pairing rejected: the code expired".to_string());
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "That pairing code has expired. Open Settings → Browser integration in GetWort and generate a new one.",
        ));
    }
    if offered != crate::manager::normalise_pairing_code(&settings.pairing_code) {
        shared.log("warn", "pairing rejected: wrong code".to_string());
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "That pairing code does not match this engine",
        ));
    }

    let token = {
        let current = settings.api_token.clone();
        if current.trim().is_empty() {
            let fresh = crate::manager::new_api_token();
            shared.update_settings(&json!({ "apiToken": fresh })).api_token
        } else {
            current
        }
    };
    // Single use: the code just spent is replaced, so a second caller holding it
    // is refused on the next attempt rather than paired twice.
    shared.rotate_pairing_code();
    shared.log("info", "browser extension paired; the code was replaced".to_string());
    Ok(Json(json!({
        "ok": true,
        "token": token,
        "version": env!("CARGO_PKG_VERSION"),
        "pairingExpiresIn": pairing_seconds_left(shared.settings().pairing_expires_at, now),
    })))
}

/// Whole seconds left on a pairing window, rounded up; 0 when it is closed.
fn pairing_seconds_left(expires_at: u64, now: u64) -> u64 {
    if crate::manager::pairing_expired(expires_at, now) {
        return 0;
    }
    let left = expires_at.saturating_sub(now);
    (left + 999) / 1000
}

async fn state(State(shared): State<Arc<Shared>>) -> Json<Value> {
    Json(json!({
        "downloads": shared.list(),
        "settings": redacted_settings(&shared),
        "security": security_summary(&shared),
        "system": shared.system(),
        "stats": shared.stats(),
    }))
}

/// The settings a browser may see: the whole struct minus the two credentials.
///
/// `skip_serializing` on the fields would break `state.json`, which has to keep
/// them; emptying them would leave a `""` that reads like "no token set". So the
/// keys are removed from the response and `security` carries the facts instead
/// (audit S3, chain C4).
fn redacted_settings(shared: &Shared) -> Value {
    crate::types::settings_for_client(&shared.settings())
}

/// What a browser is allowed to know about the credentials: that they exist, and
/// how long a pairing window has left — never the values.
fn security_summary(shared: &Shared) -> Value {
    let settings = shared.settings();
    let now = crate::util::now_ms();
    let has_code = !settings.pairing_code.trim().is_empty();
    json!({
        "tokenRequired": !settings.api_token.trim().is_empty(),
        "pairing": has_code && !crate::manager::pairing_expired(settings.pairing_expires_at, now),
        "pairingExpiresIn": pairing_seconds_left(settings.pairing_expires_at, now),
    })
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


async fn logs(State(shared): State<Arc<Shared>>) -> Json<Value> {
    Json(json!({ "logs": shared.logs() }))
}

/// Finished downloads (newest first), the calendar buckets and the per-host totals.
async fn list_history(State(shared): State<Arc<Shared>>) -> Json<Value> {
    let history = shared.finished.lock().unwrap();
    Json(json!({
        "entries": history.entries.clone(),
        "days": history.daily.clone(),
        "hosts": history.hosts.clone(),
        "today": history.today(crate::util::now_ms()),
    }))
}

/// Clear the list. The calendar and the host totals stay: they are byte counters,
/// not a log the user asked to delete.
async fn clear_history(State(shared): State<Arc<Shared>>) -> Json<Value> {
    {
        let mut history = shared.finished.lock().unwrap();
        history.clear();
        history.save(&shared.data_dir);
    }
    Json(json!({ "ok": true }))
}

/// `{days: [{day, bytes}], hosts: [{host, bytes, files}]}` for the Statistics page.
async fn daily_stats(State(shared): State<Arc<Shared>>) -> Json<Value> {
    let history = shared.finished.lock().unwrap();
    let days: Vec<Value> = history
        .daily
        .iter()
        .map(|(day, bytes)| json!({ "day": day, "bytes": bytes }))
        .collect();
    let hosts: Vec<Value> = history
        .hosts
        .iter()
        .map(|(host, totals)| json!({ "host": host, "bytes": totals.bytes, "files": totals.files }))
        .collect();
    Json(json!({ "days": days, "hosts": hosts }))
}

/// Send one test payload so the user can see the receiver answer.
async fn test_webhook(State(shared): State<Arc<Shared>>) -> Result<Json<Value>, ApiError> {
    let settings = shared.settings();
    let url = settings.webhook_url.trim().to_string();
    if url.is_empty() {
        return Err(ApiError::bad_request("Set a webhook URL first"));
    }
    let payload = json!({
        "event": "test",
        "file": {
            "name": "getwort-test.txt",
            "path": "",
            "dir": settings.download_dir,
            "size": 0,
            "url": "https://example.com/getwort-test.txt",
        },
        "download": { "id": "test", "checksum": null, "verified": null, "error": null },
        "at": crate::util::now_ms(),
    });
    let delivery = crate::webhook::deliver(&shared.client(), &url, &settings.webhook_secret, payload).await;
    shared.log(
        if delivery.ok { "info" } else { "warn" },
        format!(
            "webhook test → {url} (status {}, {} attempt(s))",
            delivery.status, delivery.attempts
        ),
    );
    Ok(Json(json!({
        "ok": delivery.ok,
        "status": delivery.status,
        "attempts": delivery.attempts,
    })))
}

/// Sockets held per host right now and the limit in force (`hosts.rs`), so the
/// UI can show what a server actually allows instead of guessing.
/// A Hugging Face repository, listed so a file can be chosen.
///
/// `?input=hf:owner/repo` lists the files; `?input=hf:owner/repo/file.gguf`
/// answers for that one file. The tree call is what makes gated repositories
/// work, because that is where the token is actually needed.
async fn hf_files(
    State(shared): State<Arc<Shared>>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let settings = shared.settings();
    let input = query.get("input").cloned().unwrap_or_default();
    let target = crate::hf::parse(&input).map_err(ApiError::bad_request)?;

    let entries =
        crate::hf::fetch_tree(&shared.client(), &target, &settings.hf_mirror, &settings.hf_token)
            .await
            .map_err(ApiError::bad_request)?;

    let chosen = match target.path.as_deref() {
        Some(path) => Some(
            crate::hf::pick(&entries, path)
                .ok_or_else(|| ApiError::not_found(format!("`{path}` is not in {}", target.repo)))?,
        ),
        None => None,
    };

    let file = match &chosen {
        Some(entry) => {
            let mut one = target.clone();
            one.path = Some(entry.path.clone());
            json!({
                "path": entry.path,
                "size": entry.size,
                "sha256": entry.sha256,
                "url": crate::hf::file_url(&one, &settings.hf_mirror).ok(),
            })
        }
        None => Value::Null,
    };

    Ok(Json(json!({
        "repo": target.repo,
        "revision": target.revision,
        "host": if settings.hf_mirror.trim().is_empty() {
            crate::hf::DEFAULT_HOST.to_string()
        } else {
            settings.hf_mirror.clone()
        },
        "gated": settings.hf_token.trim().is_empty() && entries.is_empty(),
        "file": file,
        "files": entries,
    })))
}

/// Queue one file from a repository. The Hub's published SHA-256 becomes the
/// download's checksum, so the bytes are verified by the normal finish path.
async fn hf_add(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let settings = shared.settings();
    let input = body
        .get("input")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .trim()
        .to_string();
    let mut target = crate::hf::parse(&input).map_err(ApiError::bad_request)?;
    if let Some(path) = body.get("path").and_then(|value| value.as_str()) {
        if !path.trim().is_empty() {
            target.path = Some(path.trim().to_string());
        }
    }
    let path = target
        .path
        .clone()
        .ok_or_else(|| ApiError::bad_request("Which file? Pass {input} with a path, or {path}"))?;

    // The tree call gives the published hash and the real size. It is best
    // effort: a huge repository still downloads if the listing is unavailable.
    let known = crate::hf::fetch_tree(&shared.client(), &target, &settings.hf_mirror, &settings.hf_token)
        .await
        .ok()
        .and_then(|entries| crate::hf::pick(&entries, &path));

    let url = crate::hf::file_url(&target, &settings.hf_mirror).map_err(ApiError::bad_request)?;
    let record = shared
        .add(AddInput {
            url: url.clone(),
            mirrors: Vec::new(),
            priority: body
                .get("priority")
                .and_then(|value| value.as_u64())
                .map(|value| value as u8),
            limit: None,
            max_retries: None,
            dir: body
                .get("dir")
                .and_then(|value| value.as_str())
                .map(str::to_string),
            file_name: Some(
                path.rsplit('/')
                    .next()
                    .unwrap_or(path.as_str())
                    .to_string(),
            ),
            connections: None,
            checksum: known.as_ref().and_then(|entry| entry.sha256.clone()),
            checksum_type: Some("sha256".to_string()),
            headers: crate::hf::download_headers(&settings.hf_token),
            start: body
                .get("start")
                .and_then(|value| value.as_bool())
                .unwrap_or(true),
        })
        .map_err(ApiError::bad_request)?;

    shared.log(
        "info",
        format!(
            "Hugging Face: {}/{} → {}",
            target.repo,
            path,
            record.file_name
        ),
    );

    Ok(Json(json!({
        "download": record,
        "resolved": {
            "repo": target.repo,
            "revision": target.revision,
            "path": path,
            "url": url,
            "size": known.as_ref().map(|entry| entry.size),
            "sha256": known.as_ref().and_then(|entry| entry.sha256.clone()),
        },
    })))
}

/// What is behind a page, according to `yt-dlp` — the first half of a video
/// download. `available: false` with a readable `error` is a valid answer: the
/// binary is optional and the UI has to say so instead of breaking.
async fn video_probe(
    State(shared): State<Arc<Shared>>,
    Query(query): Query<HashMap<String, String>>,
) -> Json<Value> {
    let settings = shared.settings();
    let bin = crate::video::binary(&settings.yt_dlp_bin);
    let url = query.get("url").cloned().unwrap_or_default();
    if url.trim().is_empty() {
        return Json(json!({
            "available": false,
            "bin": bin,
            "error": "Pass ?url=https://… to resolve a page",
        }));
    }
    match crate::video::version(&bin).await {
        Err(error) => Json(json!({ "available": false, "bin": bin, "error": error })),
        Ok(version) => match crate::video::probe(&bin, url.trim()).await {
            Ok(info) => Json(json!({
                "available": true,
                "bin": bin,
                "version": version,
                "info": info,
            })),
            Err(error) => Json(json!({
                "available": true,
                "bin": bin,
                "version": version,
                "error": error,
            })),
        },
    }
}

/// Resolve the chosen quality into a direct URL and hand it to the normal queue:
/// the download then has every feature any other download has.
async fn video_add(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let settings = shared.settings();
    let bin = crate::video::binary(&settings.yt_dlp_bin);
    let url = body
        .get("url")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .trim()
        .to_string();
    if url.is_empty() {
        return Err(ApiError::bad_request("Pass {url}"));
    }
    let mode = body
        .get("mode")
        .and_then(|value| value.as_str())
        .unwrap_or("video");

    // Which format? An explicit id wins; otherwise ask yt-dlp for the list and
    // take the best one for the mode.
    let format_id = match body.get("formatId").and_then(|value| value.as_str()) {
        Some(id) if !id.trim().is_empty() => id.trim().to_string(),
        _ => {
            let info = crate::video::probe(&bin, &url)
                .await
                .map_err(|error| ApiError::bad_request(error))?;
            crate::video::best(&info, mode)
                .map(|format| format.id)
                .ok_or_else(|| ApiError::bad_request("yt-dlp found no format for that mode"))?
        }
    };

    let resolved = crate::video::resolve(&bin, &url, &format_id)
        .await
        .map_err(|error| ApiError::bad_request(error))?;

    let record = shared
        .add(AddInput {
            url: resolved.url.clone(),
            mirrors: Vec::new(),
            priority: body
                .get("priority")
                .and_then(|value| value.as_u64())
                .map(|value| value as u8),
            limit: None,
            max_retries: None,
            dir: body
                .get("dir")
                .and_then(|value| value.as_str())
                .map(str::to_string),
            file_name: Some(resolved.file_name.clone()),
            connections: None,
            checksum: None,
            checksum_type: None,
            headers: Some(resolved.headers.clone()),
            start: body
                .get("start")
                .and_then(|value| value.as_bool())
                .unwrap_or(true),
        })
        .map_err(|error| ApiError::bad_request(error))?;

    shared.log(
        "info",
        format!(
            "Video: {} → {} (format {}{})",
            url,
            resolved.file_name,
            resolved.format_id,
            if resolved.stream {
                ", segmented stream"
            } else {
                ""
            }
        ),
    );

    Ok(Json(json!({
        "download": record,
        "resolved": {
            "formatId": resolved.format_id,
            "fileName": resolved.file_name,
            "page": url,
            "stream": resolved.stream,
        },
    })))
}

/// Everything the Mission Control screen needs, in one call: the queue, the
/// bytes, the hosts, the disk guard, what is waiting for attention and what the
/// automation layer did last.
async fn mission(State(shared): State<Arc<Shared>>) -> Json<Value> {
    let settings = shared.settings();
    let downloads = shared.downloads.lock().unwrap().clone();
    let mut active = 0usize;
    let mut queued = 0usize;
    let mut paused = 0usize;
    let mut failed = 0usize;
    let mut completed = 0usize;
    let mut speed = 0.0f64;
    for record in &downloads {
        match record.status {
            crate::types::Status::Downloading | crate::types::Status::Probing => active += 1,
            crate::types::Status::Queued => queued += 1,
            crate::types::Status::Paused => paused += 1,
            crate::types::Status::Failed => failed += 1,
            crate::types::Status::Completed => completed += 1,
            crate::types::Status::Canceled => {}
        }
        speed += record.speed;
    }

    let at_now = crate::util::now_ms();
    let (free, total) = crate::config::disk_space(&settings.download_dir);
    let (dna_entries, dna_missing, dna_changed) = shared.dna.lock().unwrap().summary();
    let runs = shared.pilot_runs.lock().unwrap();
    let last_run = runs.front().cloned();
    drop(runs);

    // Everything a person would want to be told, in one list.
    let mut alerts: Vec<Value> = Vec::new();
    for record in downloads.iter().filter(|record| record.status == crate::types::Status::Failed) {
        alerts.push(json!({
            "level": "error",
            "text": format!("{} — {}", record.file_name, record.error.clone().unwrap_or_else(|| "failed".to_string())),
            "downloadId": record.id,
        }));
    }
    for entry in shared.dna.lock().unwrap().entries.iter().take(20) {
        match entry.state {
            crate::dna::DnaState::Missing => alerts.push(json!({
                "level": "warn",
                "text": format!("{} was moved or deleted outside GetWort", entry.file_name),
                "dnaId": entry.id,
            })),
            crate::dna::DnaState::Changed => alerts.push(json!({
                "level": "warn",
                "text": format!("{} changed on disk since it was verified", entry.file_name),
                "dnaId": entry.id,
            })),
            _ => {}
        }
    }
    for host in shared.hosts.list().iter().take(6) {
        if let Some(seconds) = host.parked_seconds {
            if seconds > 0 {
                alerts.push(json!({
                    "level": "warn",
                    "text": format!("{} asked us to wait {}s", host.host, seconds),
                }));
            }
        }
    }
    if free > 0 && free < settings.min_free_disk {
        alerts.push(json!({
            "level": "error",
            "text": format!("Only {} free where downloads go", crate::util::format_bytes(free)),
        }));
    }

    Json(json!({
        "queue": {
            "active": active,
            "queued": queued,
            "paused": paused,
            "failed": failed,
            "completed": completed,
            "total": downloads.len(),
        },
        "speed": { "now": speed, "limit": shared.limiter.rate() },
        "bytes": {
            "session": shared.session_total(),
            "allTime": shared.all_time(),
            "today": shared.finished.lock().unwrap().today(at_now),
        },
        "hosts": shared.hosts.list().into_iter().take(6).collect::<Vec<_>>(),
        "hostsTotal": shared.hosts.list().len(),
        "disk": { "free": free, "total": total, "floor": settings.min_free_disk },
        "dna": { "entries": dna_entries, "missing": dna_missing, "changed": dna_changed },
        "automation": {
            "pipelines": settings.pipelines.len(),
            "enabled": settings.pipelines.iter().filter(|pipeline| pipeline.enabled).count(),
            "lastRun": last_run,
        },
        "alerts": alerts,
        "uptime": shared.started.elapsed().as_secs(),
    }))
}

/// File DNA: every finished file with its verdict.
async fn list_dna(State(shared): State<Arc<Shared>>, Query(query): Query<HashMap<String, String>>) -> Json<Value> {
    let dna = shared.dna.lock().unwrap();
    let entries: Vec<Value> = dna
        .entries
        .iter()
        .filter(|entry| {
            query
                .get("id")
                .map(|id| &entry.id == id)
                .unwrap_or(true)
        })
        .map(|entry| json!(entry))
        .collect();
    let (total, missing, changed) = dna.summary();
    Json(json!({
        "entries": entries,
        "total": total,
        "missing": missing,
        "changed": changed,
    }))
}

/// Re-hash one entry (or every entry that has never been hashed).
async fn verify_dna(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let id = body.get("id").and_then(|value| value.as_str()).map(str::to_string);
    let at = crate::util::now_ms();
    let targets: Vec<String> = if let Some(id) = id.clone() {
        vec![id]
    } else {
        let dna = shared.dna.lock().unwrap();
        dna.entries
            .iter()
            .filter(|entry| entry.sha256.is_none())
            .take(20)
            .map(|entry| entry.id.clone())
            .collect()
    };

    if targets.is_empty() {
        return Ok(Json(json!({ "checked": 0, "entries": [] })));
    }

    // Hashing is blocking and can take seconds on a big file: keep it off the
    // request thread's reactor.
    let mut results = Vec::new();
    for target in targets {
        let shared = shared.clone();
        let target_clone = target.clone();
        let checked = tokio::task::spawn_blocking(move || {
            let mut dna = shared.dna.lock().unwrap();
            dna.verify(&target_clone, at)
        })
        .await
        .map_err(|error| ApiError::bad_request(format!("verify crashed: {error}")))?;
        match checked {
            Ok(entry) => results.push(json!(entry)),
            Err(error) => return Err(ApiError::not_found(error)),
        }
    }
    {
        let dna = shared.dna.lock().unwrap();
        dna.save(&shared.data_dir);
    }
    Ok(Json(json!({ "checked": results.len(), "entries": results })))
}

async fn list_pipelines(State(shared): State<Arc<Shared>>) -> Json<Value> {
    let settings = shared.settings();
    Json(json!({
        "pipelines": settings.pipelines,
        "templates": crate::pilot::templates(),
    }))
}

/// Run one pipeline by hand against a download (the *Run now* button, and how a
/// fresh pipeline is tried before it is trusted).
async fn run_pipeline(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let pipeline_id = body
        .get("pipelineId")
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    let download_id = body
        .get("downloadId")
        .and_then(|value| value.as_str())
        .unwrap_or_default();

    let settings = shared.settings();
    let pipeline = settings
        .pipelines
        .iter()
        .find(|pipeline| pipeline.id == pipeline_id)
        .cloned()
        .ok_or_else(|| ApiError::not_found("No such pipeline"))?;

    // Without an explicit download, use the most recent finished one.
    let record = match shared.get(download_id) {
        Some(record) => record,
        None => shared
            .downloads
            .lock()
            .unwrap()
            .iter()
            .filter(|record| record.status == crate::types::Status::Completed)
            .max_by_key(|record| record.completed_at.unwrap_or(0))
            .cloned()
            .ok_or_else(|| ApiError::bad_request("Nothing has finished yet to run it on"))?,
    };

    let run = crate::pilot::run(&shared, &pipeline, &record);
    shared.push_pilot_run(run.clone());
    Ok(Json(json!(run)))
}

async fn list_runs(State(shared): State<Arc<Shared>>) -> Json<Value> {
    let runs = shared.pilot_runs.lock().unwrap();
    Json(json!({ "runs": runs.iter().collect::<Vec<_>>() }))
}

/// Where the browser-side native messaging manifests live, and whether they are
/// there right now. The extension does not need this to work — it is how the
/// *Browser integration* panel can say "installed" instead of guessing.
async fn native_status() -> Json<Value> {
    Json(json!(crate::native::status()))
}

/// Write the manifests for one extension id. Chrome derives the origin from the
/// id, so the user has to paste it; Firefox matches the gecko id and is always
/// included.
async fn native_install(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let extension_id = body
        .get("extensionId")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_string();
    match crate::native::install(&extension_id) {
        Ok(report) => {
            shared.log(
                "info",
                format!(
                    "native messaging host installed for {} ({})",
                    report.extension_id,
                    report.written.len()
                ),
            );
            Ok(Json(json!(report)))
        }
        Err(error) => Err(ApiError::bad_request(error.to_string())),
    }
}

async fn list_hosts(State(shared): State<Arc<Shared>>) -> Json<Value> {
    let (sockets, granted, waits) = shared.hosts.snapshot();
    Json(json!({
        "hosts": shared.hosts.list(),
        "sockets": sockets,
        "granted": granted,
        "waits": waits,
        "maxPerHost": shared.settings().max_per_host,
    }))
}

/// Forget what we learned about one host (`{"host": "…"}`) or about all of them.
async fn forget_host(State(shared): State<Arc<Shared>>, Json(body): Json<Value>) -> Json<Value> {
    let host = body
        .get("host")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let cleared = if host.is_empty() {
        shared.hosts.forget_all()
    } else if shared.hosts.forget(&host) {
        1
    } else {
        0
    };
    Json(json!({ "cleared": cleared, "hosts": shared.hosts.list() }))
}

/// Ask GitHub for the newest release tag. A network failure is reported, never
/// fatal — the desktop app must keep working offline.
///
/// We ask for the release *list* rather than `/releases/latest`: GitHub's
/// "latest" endpoint skips drafts and pre-releases, so a repository whose only
/// releases are marked pre-release answers `404 Not Found` there even though
/// releases exist. The list also lets us match the highest tag instead of the
/// most recently created one.
async fn check_update(State(shared): State<Arc<Shared>>) -> Json<Value> {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let client = shared.client();
    let checked_at = crate::util::now_ms();

    let response = client
        .get("https://api.github.com/repos/zougar99/getwort/releases?per_page=30")
        .header(header::ACCEPT, "application/vnd.github+json")
        .timeout(std::time::Duration::from_secs(8))
        .send()
        .await;

    let releases = match response {
        Ok(response) if response.status().is_success() => {
            let raw = response.text().await.unwrap_or_default();
            match serde_json::from_str::<Value>(&raw) {
                Ok(value) => value,
                Err(_) => {
                    return Json(json!({
                        "ok": false,
                        "current": current,
                        "checkedAt": checked_at,
                        "error": "GitHub sent something that is not JSON",
                    }))
                }
            }
        }
        Ok(response) => {
            let status = response.status();
            let hint = if status.as_u16() == 404 {
                " — the repository is private, or it has no published release"
            } else {
                ""
            };
            return Json(json!({
                "ok": false,
                "current": current,
                "checkedAt": checked_at,
                "error": format!("GitHub answered {status}{hint}"),
            }));
        }
        Err(error) => {
            return Json(json!({
                "ok": false,
                "current": current,
                "checkedAt": checked_at,
                "error": format!("{error}"),
            }))
        }
    };

    // Highest tag wins, not the newest `created_at`: a late patch release on an
    // older line must not win over a higher version.
    let mut best: Option<(String, String, bool)> = None;
    if let Some(entries) = releases.as_array() {
        for entry in entries {
            if entry.get("draft").and_then(Value::as_bool).unwrap_or(false) {
                continue;
            }
            let tag = entry
                .get("tag_name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim_start_matches('v')
                .to_string();
            if tag.is_empty() {
                continue;
            }
            let url = entry
                .get("html_url")
                .and_then(Value::as_str)
                .unwrap_or("https://github.com/zougar99/getwort/releases")
                .to_string();
            let prerelease = entry
                .get("prerelease")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let take = match &best {
                Some((tagged, _, _)) => version_is_newer(&tag, tagged),
                None => true,
            };
            if take {
                best = Some((tag, url, prerelease));
            }
        }
    }

    let Some((tag, url, prerelease)) = best else {
        return Json(json!({
            "ok": false,
            "current": current,
            "checkedAt": checked_at,
            "error": "GitHub has no published release for this repository yet",
        }));
    };

    Json(json!({
        "ok": true,
        "current": current,
        "latest": tag,
        "url": url,
        "prerelease": prerelease,
        "newer": version_is_newer(&tag, &current),
        "ahead": version_is_newer(&current, &tag),
        "checkedAt": checked_at,
    }))
}

/// Naive semver compare: `1.2.10` is newer than `1.2.9`, `v` prefixes ignored.
fn version_is_newer(candidate: &str, current: &str) -> bool {
    fn parts(text: &str) -> Vec<u64> {
        text.trim_start_matches('v')
            .split(['.', '-', '+'])
            .map(|piece| piece.parse::<u64>().unwrap_or(0))
            .collect()
    }
    let left = parts(candidate);
    let right = parts(current);
    for index in 0..left.len().max(right.len()) {
        let a = left.get(index).copied().unwrap_or(0);
        let b = right.get(index).copied().unwrap_or(0);
        if a != b {
            return a > b;
        }
    }
    false
}

async fn check_watchers(State(shared): State<Arc<Shared>>) -> Json<Value> {
    shared.check_watchers_now();
    Json(json!({ "ok": true }))
}

/// Optional API token. The UI sends it as `Authorization: Bearer …` (or
/// `?token=` for EventSource, which cannot set headers).
async fn require_token(
    State(shared): State<Arc<Shared>>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let token = shared.settings().api_token;
    if token.trim().is_empty() {
        return next.run(request).await;
    }
    let path = request.uri().path().to_string();
    // Health is how a client discovers the engine, and pairing is how it gets a
    // token in the first place: both have to stay reachable without one.
    if !path.starts_with("/api/") || path == "/api/health" || path == "/api/pair" {
        return next.run(request).await;
    }

    let header_ok = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .map(|value| {
            value
                .strip_prefix("Bearer ")
                .map(|rest| rest.trim() == token.trim())
                .unwrap_or(false)
        })
        .unwrap_or(false);
    let query_ok = request.uri().query().map(|query| {
        query.split('&').any(|pair| {
            matches!(
                pair.split_once('='),
                Some(("token", value)) if value == token.trim()
            )
        })
    }).unwrap_or(false);

    if header_ok || query_ok {
        return next.run(request).await;
    }

    let mut response = Json(json!({ "error": "Missing or wrong API token" })).into_response();
    *response.status_mut() = StatusCode::UNAUTHORIZED;
    response
}

async fn set_turbo(State(shared): State<Arc<Shared>>, Json(body): Json<Value>) -> Json<Value> {
    let minutes = body
        .get("minutes")
        .and_then(|value| value.as_u64())
        .unwrap_or(30)
        .min(24 * 60);
    shared.set_turbo(minutes);
    shared.tick();
    Json(json!({ "ok": true, "until": shared.turbo_until() }))
}

/// Hash a file on this machine (the checksum helper in Settings → Tools).
async fn tool_hash(
    State(_shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let path = body
        .get("path")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::bad_request("Choose a file first"))?;
    let algorithm = body
        .get("algorithm")
        .and_then(|value| value.as_str())
        .unwrap_or("sha256")
        .to_lowercase();
    if !matches!(algorithm.as_str(), "sha256" | "sha1" | "md5") {
        return Err(ApiError::bad_request("Unknown algorithm"));
    }
    if !std::path::Path::new(&path).is_file() {
        return Err(ApiError::not_found("That file does not exist"));
    }
    let target = path.clone();
    let method = algorithm.clone();
    let hash = tokio::task::spawn_blocking(move || crate::job::hash_file(&target, &method))
        .await
        .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "Hash task failed"))?
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    Ok(Json(json!({ "path": path, "algorithm": algorithm, "hash": hash })))
}

/// Repair the browser integration from the app: rewrite the manifests this
/// machine has, fix their id list, and on Windows write the registry keys.
async fn native_repair() -> Result<Json<Value>, ApiError> {
    let done = crate::native::ensure();
    Ok(Json(json!({ "repaired": done })))
}

/// Is the LocalSend receiver on, and where do files land?
async fn lan_status() -> Result<Json<Value>, ApiError> {
    Ok(Json(crate::localsend::status()))
}

/// Start receiving files from a phone.
///
/// Off unless asked for, and the answer says what it is: `protocol: "http"`
/// means the phone will show its unencrypted warning, which is the truth. A PIN
/// turns "anyone on this network" into "anyone who knows six digits".
async fn lan_start(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let port = body
        .get("port")
        .and_then(|value| value.as_u64())
        .map(|value| value as u16)
        .unwrap_or(crate::localsend::DEFAULT_PORT);
    if port < 1024 {
        return Err(ApiError::bad_request(
            "pick a port above 1023 — a phone cannot reach a privileged one here",
        ));
    }
    let pin = body
        .get("pin")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let dir = body
        .get("dir")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::localsend::default_dir(&shared));
    let alias = body
        .get("alias")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "GetWort".to_string());
    let receiver = crate::localsend::Receiver::new(alias, pin, dir, port);
    crate::localsend::start(receiver)
        .await
        .map_err(|error| ApiError::bad_request(error.to_string()))?;
    Ok(Json(crate::localsend::status()))
}

/// Send finished files to another LocalSend device (a phone, usually).
async fn lan_send(Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let to = body
        .get("to")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::bad_request("to is missing — a host or host:port"))?;
    let pin = body
        .get("pin")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let files: Vec<PathBuf> = body
        .get("files")
        .and_then(|value| value.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|entry| entry.as_str())
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default();
    if files.is_empty() {
        return Err(ApiError::bad_request("files is missing — a list of paths"));
    }
    let outgoing = crate::localsend::Outgoing { target: to, pin, files };
    let result = crate::localsend::send(&outgoing)
        .await
        .map_err(|error| ApiError::bad_request(error.to_string()))?;
    Ok(Json(result))
}

/// A magnet link or a .torrent file, handed to the sidecar.
async fn torrent_start(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let source = body
        .get("source")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::bad_request("source is missing — a magnet link or a .torrent path"))?;
    let dir = body
        .get("dir")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::localsend::default_dir(&shared));
    let result = crate::torrent::start(&source, &dir)
        .map_err(|error| ApiError::bad_request(error.to_string()))?;
    Ok(Json(result))
}

async fn torrent_status() -> Result<Json<Value>, ApiError> {
    Ok(Json(crate::torrent::status()))
}

async fn torrent_stop() -> Result<Json<Value>, ApiError> {
    crate::torrent::stop();
    Ok(Json(crate::torrent::status()))
}

async fn lan_stop() -> Result<Json<Value>, ApiError> {
    crate::localsend::stop();
    Ok(Json(crate::localsend::status()))
}

/// Combine a video-only download with an audio-only one.
///
/// This is the half of "video support" that a page with split streams needs:
/// 1080p arrives as two files everywhere except in the players that remux them.
/// ffmpeg does the remux, `-c copy` means no re-encode, and when ffmpeg is not
/// on this machine the answer says so instead of half-finishing a file.
async fn tool_mux(
    State(_shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let read_path = |key: &str| -> Result<PathBuf, ApiError> {
        body.get(key)
            .and_then(|value| value.as_str())
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| ApiError::bad_request(format!("{key} is missing")))
    };
    let video = read_path("video")?;
    let audio = read_path("audio")?;
    if !video.is_file() {
        return Err(ApiError::not_found(format!(
            "{} is not there",
            video.display()
        )));
    }
    if !audio.is_file() {
        return Err(ApiError::not_found(format!(
            "{} is not there",
            audio.display()
        )));
    }
    let asked = body.get("container").and_then(|value| value.as_str());
    let extension = crate::mux::container(&video, &audio, asked);
    let out = match body.get("out").and_then(|value| value.as_str()) {
        Some(name) if !name.trim().is_empty() => PathBuf::from(name.trim()),
        _ => {
            let stem = video
                .file_stem()
                .and_then(|value| value.to_str())
                .unwrap_or("combined");
            let stem = stem
                .trim_end_matches(".video")
                .trim_end_matches("-video")
                .trim_end_matches(".audio");
            video
                .with_file_name(format!("{stem}.muxed.{extension}"))
        }
    };
    let Some(binary) = crate::mux::find() else {
        return Err(ApiError::new(
            StatusCode::FAILED_DEPENDENCY,
            "ffmpeg is not on this machine — install it, or set GETWORT_FFMPEG to its path",
        ));
    };
    let (v, a, o, bin) = (video.clone(), audio.clone(), out.clone(), binary.clone());
    tokio::task::spawn_blocking(move || crate::mux::run(&bin, &v, &a, &o))
        .await
        .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "Mux task failed"))?
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    let size = std::fs::metadata(&out).map(|meta| meta.len()).unwrap_or(0);
    Ok(Json(json!({
        "out": out.to_string_lossy(),
        "bytes": size,
        "ffmpeg": binary.to_string_lossy(),
        "video": video.to_string_lossy(),
        "audio": audio.to_string_lossy(),
    })))
}

/// Probe a URL without downloading it: status, size, ranges and latency.
async fn tool_check(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let url = body
        .get("url")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::bad_request("Paste a link first"))?;
    let parsed =
        reqwest::Url::parse(&url).map_err(|_| ApiError::bad_request("That is not a valid URL"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(ApiError::bad_request("Only http and https are supported"));
    }

    // The same session the extension hands over for the download itself, so the
    // probe answers the question that matters — "can *this* engine fetch it?" —
    // instead of "can an anonymous HEAD reach it?". Without this a logged-in
    // file answered 403 here while the download would have worked.
    let headers = body.get("headers").and_then(|value| value.as_object()).map(|map| {
        map.iter()
            .filter_map(|(key, value)| value.as_str().map(|text| (key.clone(), text.to_string())))
            .collect::<Vec<(String, String)>>()
    });

    let started = std::time::Instant::now();
    let client = shared.client();
    let mut request = client
        .head(parsed.clone())
        .timeout(std::time::Duration::from_secs(15));
    for (name, value) in headers.unwrap_or_default() {
        if let (Ok(name), Ok(value)) = (
            reqwest::header::HeaderName::from_bytes(name.as_bytes()),
            reqwest::header::HeaderValue::from_str(&value),
        ) {
            request = request.header(name, value);
        }
    }
    let response = request.send().await;
    let (status, size, resumable, content_type) = match response {
        Ok(response) => {
            let status = response.status();
            let headers = response.headers();
            let size = headers
                .get(header::CONTENT_LENGTH)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(0);
            let resumable = headers.contains_key(header::ACCEPT_RANGES);
            let content_type = headers
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .map(|value| value.to_string());
            (status.as_u16(), size, resumable, content_type)
        }
        Err(error) => {
            return Ok(Json(json!({
                "ok": false,
                "url": url,
                "error": format!("{error}"),
                "ms": started.elapsed().as_millis() as u64,
            })))
        }
    };

    Ok(Json(json!({
        "ok": status < 400,
        "url": url,
        "status": status,
        "size": size,
        "resumable": resumable,
        "contentType": content_type,
        "ms": started.elapsed().as_millis() as u64,
    })))
}

/// Delete `*.getwort.part` files that no download in the list still owns.
async fn tool_cleanup(State(shared): State<Arc<Shared>>) -> Json<Value> {
    let settings = shared.settings();
    let owned: std::collections::HashSet<String> = shared
        .list()
        .iter()
        .map(|download| download.part_path.clone())
        .collect();

    let mut removed = Vec::new();
    let mut bytes = 0u64;
    if let Ok(entries) = std::fs::read_dir(&settings.download_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path.file_name().map(|value| value.to_string_lossy().to_string());
            let Some(name) = name else { continue };
            if !name.ends_with(".getwort.part") {
                continue;
            }
            let full = path.to_string_lossy().to_string();
            if owned.contains(&full) {
                continue;
            }
            let size = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
            if std::fs::remove_file(&path).is_ok() {
                bytes += size;
                removed.push(name);
            }
        }
    }

    shared.log(
        "info",
        format!("Cleanup removed {} stray part file(s), {bytes} bytes", removed.len()),
    );
    Json(json!({ "ok": true, "removed": removed, "bytes": bytes }))
}

async fn stats(State(shared): State<Arc<Shared>>) -> Json<Value> {
    Json(json!({
        "stats": shared.stats(),
        "history": shared.history(),
        "uptime": shared.started.elapsed().as_secs(),
    }))
}

/// Portable copy of the download list (settings-free), for backup or moving to
/// another machine.
async fn export_downloads(State(shared): State<Arc<Shared>>) -> Json<Value> {
    let downloads: Vec<Value> = shared
        .list()
        .into_iter()
        .map(|download| {
            json!({
                "url": download.url,
                "urls": download.urls,
                "fileName": download.file_name,
                "dir": download.dir,
                "connections": download.connections,
                "priority": download.priority,
                "limit": download.limit,
                "maxRetries": download.max_retries,
                "checksum": download.checksum,
                "checksumType": download.checksum_type,
                "headers": download.headers,
                "status": download.status.as_str(),
                "size": download.size,
                "downloaded": download.downloaded,
                "createdAt": download.created_at,
            })
        })
        .collect();
    Json(json!({
        "format": "getwort",
        "version": 1,
        "exportedAt": crate::util::now_ms(),
        "downloads": downloads,
    }))
}

async fn import_downloads(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let data = body
        .get("data")
        .and_then(|value| value.as_str())
        .ok_or_else(|| ApiError::bad_request("Missing the file contents"))?;
    let format = body
        .get("format")
        .and_then(|value| value.as_str())
        .unwrap_or("getwort");
    let start = body.get("start").and_then(|value| value.as_bool()).unwrap_or(true);

    let inputs = match format {
        "aria2" => parse_aria2_input(data, start)?,
        "metalink" => parse_metalink(data, start)?,
        // Contents win over the label: a .meta4 the user pasted still works.
        _ if data.contains("<metalink") || data.contains("<file name=") => parse_metalink(data, start)?,
        _ => parse_getwort_export(data, start)?,
    };
    if inputs.is_empty() {
        return Err(ApiError::bad_request("Nothing to import"));
    }

    let mut added = Vec::new();
    let mut errors = Vec::new();
    for input in inputs {
        let url = input.url.clone();
        match shared.add(input) {
            Ok(download) => added.push(json!(download)),
            Err(error) => errors.push(json!({ "url": url, "error": error })),
        }
    }
    Ok(Json(json!({
        "added": added,
        "errors": errors,
        "downloads": shared.list(),
    })))
}

/// Minimal metalink reader: `<file name="…">` with `<url>` mirrors and a
/// `<hash type="sha-256">`. Enough for the .meta4 files aria2 and mirror sites
/// publish, without pulling an XML dependency into the engine.
fn parse_metalink(data: &str, start: bool) -> Result<Vec<AddInput>, ApiError> {
    fn attribute(tag: &str, name: &str) -> Option<String> {
        let index = tag.find(&format!("{name}="))?;
        let rest = &tag[index + name.len() + 1..];
        let quote = rest.chars().next()?;
        if quote != '"' && quote != '\'' {
            return None;
        }
        let body = &rest[1..];
        let end = body.find(quote)?;
        Some(body[..end].to_string())
    }

    let mut inputs = Vec::new();
    for block in data.split("<file").skip(1) {
        let name = attribute(block, "name").unwrap_or_default();

        let mut urls: Vec<String> = Vec::new();
        let mut rest = block;
        while let Some(open) = rest.find("<url") {
            let after = &rest[open..];
            let Some(tag_end) = after.find('>') else { break };
            let body = &after[tag_end + 1..];
            let Some(close) = body.find("</url>") else { break };
            let url = body[..close].trim().to_string();
            if url.starts_with("http") && !urls.iter().any(|known| known == &url) {
                urls.push(url);
            }
            rest = &body[close + 6..];
        }

        if urls.is_empty() {
            continue;
        }

        let mut checksum = None;
        let mut checksum_type = None;
        let mut hashes = block;
        while let Some(open) = hashes.find("<hash") {
            let after = &hashes[open..];
            let Some(tag_end) = after.find('>') else { break };
            let tag = &after[..tag_end];
            let body = &after[tag_end + 1..];
            let Some(close) = body.find("</hash>") else { break };
            let algorithm = attribute(tag, "type").unwrap_or_default().to_lowercase();
            let value = body[..close].trim().to_string();
            if !value.is_empty() {
                let mapped = match algorithm.as_str() {
                    "sha-256" | "sha256" => Some("sha256"),
                    "sha-1" | "sha1" => Some("sha1"),
                    "md5" => Some("md5"),
                    _ => None,
                };
                if let Some(mapped) = mapped {
                    checksum = Some(value);
                    checksum_type = Some(mapped.to_string());
                    break;
                }
            }
            hashes = &body[close + 7..];
        }

        inputs.push(AddInput {
            url: urls[0].clone(),
            mirrors: urls[1..].to_vec(),
            priority: None,
            limit: None,
            max_retries: None,
            dir: None,
            file_name: if name.trim().is_empty() { None } else { Some(name) },
            connections: None,
            checksum,
            checksum_type,
            headers: None,
            start,
        });
    }

    if inputs.is_empty() {
        return Err(ApiError::bad_request("No <file> entries in that metalink"));
    }
    Ok(inputs)
}

fn parse_getwort_export(data: &str, start: bool) -> Result<Vec<AddInput>, ApiError> {
    let parsed: Value = serde_json::from_str(data)
        .map_err(|_| ApiError::bad_request("That is not a GetWort export file"))?;
    let list = parsed
        .get("downloads")
        .and_then(|value| value.as_array())
        .cloned()
        .or_else(|| parsed.as_array().cloned())
        .ok_or_else(|| ApiError::bad_request("That is not a GetWort export file"))?;

    Ok(list
        .into_iter()
        .filter_map(|entry| {
            let url = entry.get("url").and_then(|value| value.as_str())?.to_string();
            let mut mirrors: Vec<String> = entry
                .get("urls")
                .and_then(|value| value.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str())
                        .map(|item| item.to_string())
                        .collect()
                })
                .unwrap_or_default();
            mirrors.retain(|mirror| mirror != &url);
            Some(AddInput {
                url,
                mirrors,
                priority: entry
                    .get("priority")
                    .and_then(|value| value.as_u64())
                    .map(|value| value as u8),
                limit: entry.get("limit").and_then(|value| value.as_u64()),
                max_retries: entry
                    .get("maxRetries")
                    .and_then(|value| value.as_u64())
                    .map(|value| value as u32),
                dir: entry
                    .get("dir")
                    .and_then(|value| value.as_str())
                    .map(|value| value.to_string()),
                file_name: entry
                    .get("fileName")
                    .and_then(|value| value.as_str())
                    .map(|value| value.to_string()),
                connections: entry
                    .get("connections")
                    .and_then(|value| value.as_u64())
                    .map(|value| value as u32),
                checksum: entry
                    .get("checksum")
                    .and_then(|value| value.as_str())
                    .map(|value| value.to_string()),
                checksum_type: entry
                    .get("checksumType")
                    .and_then(|value| value.as_str())
                    .map(|value| value.to_string()),
                headers: entry.get("headers").and_then(|value| {
                    value.as_object().map(|object| {
                        object
                            .iter()
                            .filter_map(|(key, value)| {
                                value.as_str().map(|value| (key.clone(), value.to_string()))
                            })
                            .collect()
                    })
                }),
                start,
            })
        })
        .collect())
}

/// aria2's `-i` input file: bare URLs plus indented `key=value` options.
fn parse_aria2_input(data: &str, start: bool) -> Result<Vec<AddInput>, ApiError> {
    let mut inputs: Vec<AddInput> = Vec::new();
    for raw in data.lines() {
        let line = raw.trim_end();
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let indented = line.starts_with(' ') || line.starts_with('\t');
        if !indented && (line.starts_with("http://") || line.starts_with("https://")) {
            inputs.push(AddInput {
                url: line.trim().to_string(),
                mirrors: Vec::new(),
                priority: None,
                limit: None,
                max_retries: None,
                dir: None,
                file_name: None,
                connections: None,
                checksum: None,
                checksum_type: None,
                headers: None,
                start,
            });
            continue;
        }
        let Some(entry) = inputs.last_mut() else {
            continue;
        };
        let Some((key, value)) = line.trim().split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "dir" => entry.dir = Some(value.to_string()),
            "out" => entry.file_name = Some(value.to_string()),
            "split" | "max-connection-per-server" => {
                entry.connections = value.parse::<u32>().ok().map(|value| value.clamp(1, 32));
            }
            "max-download-limit" => {
                entry.limit = parse_rate(value);
            }
            "max-tries" => {
                entry.max_retries = value.parse::<u32>().ok().map(|value| value.clamp(1, 50));
            }
            "checksum" => {
                // aria2 writes "sha-256=<hex>"
                if let Some((kind, hash)) = value.split_once('=') {
                    entry.checksum = Some(hash.trim().to_string());
                    entry.checksum_type = Some(kind.trim().replace('-', "").to_lowercase());
                }
            }
            "referer" | "http-referer" => {
                let headers = entry.headers.get_or_insert_with(HashMap::new);
                headers.insert("Referer".to_string(), value.to_string());
            }
            "user-agent" => {
                let headers = entry.headers.get_or_insert_with(HashMap::new);
                headers.insert("User-Agent".to_string(), value.to_string());
            }
            "header" => {
                if let Some((name, header_value)) = value.split_once(':') {
                    let headers = entry.headers.get_or_insert_with(HashMap::new);
                    headers.insert(name.trim().to_string(), header_value.trim().to_string());
                }
            }
            "pause" => {
                if value == "true" {
                    entry.start = false;
                }
            }
            _ => {}
        }
    }
    Ok(inputs)
}

/// aria2 accepts `1M`, `500K`, `2M`… for rates.
fn parse_rate(value: &str) -> Option<u64> {
    let text = value.trim();
    if text.is_empty() || text == "0" {
        return Some(0);
    }
    let (number, scale) = match text.chars().last()? {
        'k' | 'K' => (&text[..text.len() - 1], 1024f64),
        'm' | 'M' => (&text[..text.len() - 1], 1024f64 * 1024.0),
        'g' | 'G' => (&text[..text.len() - 1], 1024f64 * 1024.0 * 1024.0),
        _ => (text, 1.0),
    };
    number
        .trim()
        .parse::<f64>()
        .ok()
        .map(|number| (number * scale).max(0.0) as u64)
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

/// The engine's half of Prism's "Download file" dialog.
///
/// The extension hands over the link (with the browser's session headers), the
/// record is created Paused and flagged `needsTarget`, one byte is fetched to
/// learn the real name/size/MIME, and the dialog answers it later. Nothing
/// starts until the user says so.
async fn capture_download(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let url = body
        .get("url")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_string())
        .unwrap_or_default();
    if url.is_empty() {
        return Err(ApiError::bad_request("Paste a link to download"));
    }
    let dir = body
        .get("dir")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let asked_name = body
        .get("fileName")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let headers = body.get("headers").and_then(|value| value.as_object()).map(|map| {
        map.iter()
            .filter_map(|(key, value)| value.as_str().map(|text| (key.clone(), text.to_string())))
            .collect::<HashMap<String, String>>()
    });

    let auto_named = asked_name.is_none();
    let download = shared
        .add(AddInput {
            url: url.clone(),
            mirrors: Vec::new(),
            priority: None,
            limit: None,
            max_retries: None,
            dir,
            file_name: asked_name,
            connections: None,
            checksum: None,
            checksum_type: None,
            headers: headers.clone(),
            start: false,
        })
        .map_err(ApiError::from_message)?;
    shared
        .mark_needs_target(&download.id)
        .map_err(ApiError::from_message)?;

    // The dialog has to open *now*: the extension only waits 1.2 s before it
    // gives the download back to the browser. One byte is fetched behind it and
    // arrives as a second event — size, MIME type, ranges, and the real name.
    let probe_shared = shared.clone();
    let probe_id = download.id.clone();
    tokio::spawn(async move {
        let client = probe_shared.client.read().unwrap().clone();
        if let Ok(result) = crate::probe::probe(&client, &url, headers.as_ref()).await {
            probe_shared.probe_capture(&probe_id, &result, auto_named);
        }
    });

    let record = shared.get(&download.id).unwrap_or(download);
    let dir = record.dir.clone();
    let category = record.category.clone();
    let sent_headers = record.headers.is_some();
    let (free, total) = crate::config::disk_space(&dir);
    let remembered = shared.settings().category_dirs.get(&category).cloned();
    // The three answers the save dialog can give. "pending" means a row exists
    // and the decision has not been taken yet: start now, keep it for later, or
    // cancel. The extension only needs to know that the link is owned — it is
    // told "cancel" only when the engine refuses it outright.
    Ok(Json(json!({
        "download": record,
        "decision": "pending",
        "choices": ["now", "later", "cancel"],
        "dir": dir,
        "free": free,
        "total": total,
        "remembered": remembered,
        "headers": sent_headers,
        "downloads": shared.list(),
    })))
}

/// Where do you want it? — the answer to a capture.
async fn set_download_target(
    State(shared): State<Arc<Shared>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let dir = body
        .get("dir")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let file_name = body
        .get("fileName")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let start = body
        .get("start")
        .and_then(|value| value.as_bool())
        .unwrap_or(true);
    let category = body
        .get("category")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let note = body
        .get("note")
        .and_then(|value| value.as_str())
        .map(|value| value.to_string());
    let remember = body
        .get("remember")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);

    let download = shared
        .set_target(&id, dir, file_name, start, category, note)
        .map_err(ApiError::from_message)?;
    if remember {
        shared.remember_folder(&download.category, &download.dir);
    }
    let (free, total) = crate::config::disk_space(&download.dir);
    Ok(Json(json!({
        "download": download,
        "free": free,
        "total": total,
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
    Json(json!({
        "settings": redacted_settings(&shared),
        "security": security_summary(&shared),
    }))
}

async fn patch_settings(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Json<Value> {
    shared.update_settings(&body);
    let settings = redacted_settings(&shared);
    Json(json!({
        "settings": settings,
        "security": security_summary(&shared),
        "system": shared.system(),
    }))
}

/// Free space behind a folder — the dialog prints it under the size.
async fn folder_space(
    State(shared): State<Arc<Shared>>,
    Query(params): Query<HashMap<String, String>>,
) -> Json<Value> {
    let requested = params
        .get("path")
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| shared.settings().download_dir);
    // A folder that does not exist yet borrows its parent's numbers.
    let mut probe = std::path::PathBuf::from(&requested);
    while !probe.exists() {
        match probe.parent() {
            Some(parent) if parent != probe.as_path() => probe = parent.to_path_buf(),
            _ => break,
        }
    }
    let (free, total) = crate::config::disk_space(&probe.to_string_lossy());
    Json(json!({ "path": requested, "free": free, "total": total }))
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
        Some("url") => {
            if let Some(url) = body.get("path").and_then(|value| value.as_str()) {
                if matches!(
                    reqwest::Url::parse(url).map(|parsed| parsed.scheme().to_string()),
                    Ok(scheme) if scheme == "http" || scheme == "https"
                ) {
                    crate::manager::open_external(url);
                }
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
    // The same redaction as /api/state: the event stream is a browser door too.
    let hello = json!({
        "type": "hello",
        "downloads": shared.list(),
        "settings": redacted_settings(&shared),
        "security": security_summary(&shared),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_aria2_input_files() {
        let text = "https://example.com/a.iso\n  dir=/tmp/x\n  out=a.iso\n  split=8\n  max-download-limit=2M\n  header=Referer: https://example.com\n# a comment\nhttps://example.com/b.zip\n  pause=true\n";
        let inputs = parse_aria2_input(text, true).expect("should parse");
        assert_eq!(inputs.len(), 2);
        assert_eq!(inputs[0].dir.as_deref(), Some("/tmp/x"));
        assert_eq!(inputs[0].file_name.as_deref(), Some("a.iso"));
        assert_eq!(inputs[0].connections, Some(8));
        assert_eq!(inputs[0].limit, Some(2 * 1024 * 1024));
        assert_eq!(
            inputs[0]
                .headers
                .as_ref()
                .and_then(|headers| headers.get("Referer"))
                .map(String::as_str),
            Some("https://example.com")
        );
        assert!(!inputs[1].start);
    }

    #[test]
    fn parses_getwort_exports() {
        let text = r#"{"downloads":[{"url":"https://e.com/a.bin","urls":["https://e.com/a.bin","https://m.com/a.bin"],"priority":0,"limit":1048576,"connections":4}]}"#;
        let inputs = parse_getwort_export(text, true).expect("should parse");
        assert_eq!(inputs.len(), 1);
        assert_eq!(inputs[0].mirrors, vec!["https://m.com/a.bin".to_string()]);
        assert_eq!(inputs[0].priority, Some(0));
        assert_eq!(inputs[0].connections, Some(4));
    }

    #[test]
    fn compares_versions() {
        assert!(version_is_newer("1.2.10", "1.2.9"));
        assert!(version_is_newer("v2.0.0", "1.9.9"));
        assert!(!version_is_newer("1.0.0", "1.0.0"));
        assert!(!version_is_newer("0.9.0", "1.0.0"));
        assert!(version_is_newer("1.1", "1.0.4"));
    }

    #[test]
    fn parses_metalink_files() {
        let xml = r#"<?xml version="1.0"?>
<metalink xmlns="urn:ietf:params:xml:ns:metalink">
  <file name="ubuntu.iso">
    <hash type="sha-256">ABCDEF0123</hash>
    <url priority="1">https://a.example/ubuntu.iso</url>
    <url priority="2">https://b.example/ubuntu.iso</url>
  </file>
  <file name="notes.txt">
    <hash type="md5">00ff00ff</hash>
    <url>https://c.example/notes.txt</url>
  </file>
</metalink>"#;
        let inputs = parse_metalink(xml, true).expect("metalink");
        assert_eq!(inputs.len(), 2);
        assert_eq!(inputs[0].file_name.as_deref(), Some("ubuntu.iso"));
        assert_eq!(inputs[0].url, "https://a.example/ubuntu.iso");
        assert_eq!(inputs[0].mirrors, vec!["https://b.example/ubuntu.iso".to_string()]);
        assert_eq!(inputs[0].checksum.as_deref(), Some("ABCDEF0123"));
        assert_eq!(inputs[0].checksum_type.as_deref(), Some("sha256"));
        assert_eq!(inputs[1].checksum_type.as_deref(), Some("md5"));
        assert!(parse_metalink("<metalink></metalink>", true).is_err());
    }

    #[test]
    fn parses_aria2_rates() {
        assert_eq!(parse_rate("2M"), Some(2 * 1024 * 1024));
        assert_eq!(parse_rate("500K"), Some(500 * 1024));
        assert_eq!(parse_rate("0"), Some(0));
        assert_eq!(parse_rate("123"), Some(123));
        assert_eq!(parse_rate("nope"), None);
    }

    #[test]
    fn versions_compare_numerically_not_lexically() {
        assert!(version_is_newer("1.2.10", "1.2.9"));
        assert!(!version_is_newer("1.2.9", "1.2.10"));
        assert!(version_is_newer("v1.6.1", "1.6.0"));
        assert!(version_is_newer("1.10", "1.9"));
        assert!(version_is_newer("2", "1.9.9"));
        assert!(!version_is_newer("1.6.0", "1.6.0"));
        // The live case: the newest published tag was older than this build.
        assert!(!version_is_newer("1.0.2", "1.6.0"));
        assert!(version_is_newer("1.6.0", "1.0.2"));
        // Junk is a zero, not a panic.
        assert!(!version_is_newer("", "1.0.0"));
        assert!(!version_is_newer("not-a-version", "1.0.0"));
    }

    // ---- P1: the Host/Origin gate (Stage 2A finding S2) ----------------------
    // Pure-function tests: they prove the decision table, not the wiring.

    #[test]
    fn host_header_splits_name_from_port() {
        assert_eq!(host_part("127.0.0.1:7878"), "127.0.0.1");
        assert_eq!(host_part("localhost:7878"), "localhost");
        assert_eq!(host_part("[::1]:7878"), "::1");
        assert_eq!(host_part("127.0.0.1"), "127.0.0.1");
        assert_eq!(host_part("evil.example:7878"), "evil.example");
        assert_eq!(host_part("evil.example"), "evil.example");
        // A colon with no digits after it is not a port.
        assert_eq!(host_part("::1"), "::1");
    }

    #[test]
    fn loopback_hosts_pass_and_rebinding_hosts_fail() {
        assert!(authority_ok("127.0.0.1:7878", false));
        assert!(authority_ok("localhost:7878", false));
        assert!(authority_ok("[::1]:7878", false));
        assert!(authority_ok("LOCALHOST:7878", false));
        // The attack this exists for: the page's own name arrives as Host.
        assert!(!authority_ok("evil.example:7878", false));
        assert!(!authority_ok("attacker.test", false));
        assert!(!authority_ok("127.0.0.1.nip.io:7878", false));
        // A LAN address is not local unless LAN mode is on.
        assert!(!authority_ok("192.168.1.7:7878", false));
        assert!(authority_ok("192.168.1.7:7878", true));
        // ...and a LAN-mode engine still refuses hostnames.
        assert!(!authority_ok("evil.example:7878", true));
    }

    #[test]
    fn origins_are_the_extension_the_shell_or_loopback() {
        assert!(origin_ok("moz-extension://abc-123", false));
        assert!(origin_ok("chrome-extension://abcdef", false));
        assert!(origin_ok("tauri://localhost", false));
        assert!(origin_ok("http://tauri.localhost", false));
        assert!(origin_ok("http://127.0.0.1:7878", false));
        assert!(origin_ok("http://localhost:7878", false));
        assert!(origin_ok("", false));
        assert!(!origin_ok("https://evil.example", false));
        assert!(!origin_ok("http://192.168.1.7:7878", false));
        assert!(origin_ok("http://192.168.1.7:7878", true));
        assert!(!origin_ok("null", false));
        assert!(!origin_ok("file://", false));
    }

}
