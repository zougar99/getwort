//! Health, state, system info, logs, stats, native tools and update checks.
//!
//! These read the manager's in-memory view. `health` is the one endpoint that
//! reports the security posture (`auth::security_summary`) and the pairing
//! countdown, so it is also the smoke test for the token gate.

use crate::api::prelude::*;

// ------------------------------------------------------------------- handlers

pub(crate) async fn health(State(shared): State<Arc<Shared>>) -> Json<Value> {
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
pub(crate) async fn state(State(shared): State<Arc<Shared>>) -> Json<Value> {
    Json(json!({
        "downloads": shared.list(),
        "settings": redacted_settings(&shared),
        "security": security_summary(&shared),
        "system": shared.system(),
        "stats": shared.stats(),
    }))
}

pub(crate) async fn system(State(shared): State<Arc<Shared>>) -> Json<Value> {
    Json(json!(shared.system()))
}

pub(crate) async fn logs(State(shared): State<Arc<Shared>>) -> Json<Value> {
    Json(json!({ "logs": shared.logs() }))
}

pub(crate) async fn stats(State(shared): State<Arc<Shared>>) -> Json<Value> {
    Json(json!({
        "stats": shared.stats(),
        "history": shared.history(),
        "uptime": shared.started.elapsed().as_secs(),
    }))
}

/// `{days: [{day, bytes}], hosts: [{host, bytes, files}]}` for the Statistics page.
pub(crate) async fn daily_stats(State(shared): State<Arc<Shared>>) -> Json<Value> {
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

/// Hash a file on this machine (the checksum helper in Settings → Tools).
pub(crate) async fn tool_hash(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let path = body
        .get("path")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::bad_request("Choose a file first"))?;
    // SEC-09: when the confinement gate is armed, hashing arbitrary paths is
    // an information-disclosure primitive; it is refused outside the roots.
    let roots = shared.settings().approved_download_roots.clone();
    if !roots.is_empty() {
        match crate::policy::confine(std::path::Path::new(&path), &roots) {
            crate::policy::Confinement::Inside(_) => {}
            _ => {
                return Err(ApiError::new(
                    StatusCode::FORBIDDEN,
                    "that file is outside the approved download roots",
                ))
            }
        }
    }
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

/// Ask GitHub for the newest release tag. A network failure is reported, never
/// fatal — the desktop app must keep working offline.
///
/// We ask for the release *list* rather than `/releases/latest`: GitHub's
/// "latest" endpoint skips drafts and pre-releases, so a repository whose only
/// releases are marked pre-release answers `404 Not Found` there even though
/// releases exist. The list also lets us match the highest tag instead of the
/// most recently created one.
pub(crate) async fn check_update(State(shared): State<Arc<Shared>>) -> Json<Value> {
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
pub(crate) fn version_is_newer(candidate: &str, current: &str) -> bool {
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

pub(crate) async fn check_watchers(State(shared): State<Arc<Shared>>) -> Json<Value> {
    shared.check_watchers_now();
    Json(json!({ "ok": true }))
}

pub(crate) async fn set_turbo(State(shared): State<Arc<Shared>>, Json(body): Json<Value>) -> Json<Value> {
    let minutes = body
        .get("minutes")
        .and_then(|value| value.as_u64())
        .unwrap_or(30)
        .min(24 * 60);
    shared.set_turbo(minutes);
    shared.tick();
    Json(json!({ "ok": true, "until": shared.turbo_until() }))
}

/// Where the browser-side native messaging manifests live, and whether they are
/// there right now. The extension does not need this to work — it is how the
/// *Browser integration* panel can say "installed" instead of guessing.
pub(crate) async fn native_status() -> Json<Value> {
    Json(json!(crate::native::status()))
}

/// Write the manifests for one extension id. Chrome derives the origin from the
/// id, so the user has to paste it; Firefox matches the gecko id and is always
/// included.
pub(crate) async fn native_install(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let extension_id = body
        .get("extensionId")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .trim()
        .to_string();
    // A6 boundary: validate the id before anything is queued, so an approval
    // can never be acted on that could not possibly have been meant.
    let id_ok = extension_id.is_empty()
        || crate::native::looks_like_chrome_id(&extension_id)
        || crate::native::looks_like_gecko_id(&extension_id);
    if !id_ok {
        return Err(ApiError::bad_request(
            "That does not look like an add-on id: Chrome uses 32 letters a-p, Firefox uses name@example",
        ));
    }
    // A6: the decision to register a native messaging host is a user
    // decision. This endpoint no longer writes anything; it queues an
    // approval bound to exactly this id, and the manifest write happens only
    // after the human approves (single-use, expiring — see approval.rs).
    let effective_id = if extension_id.is_empty() {
        "the ids this repository builds".to_string()
    } else {
        extension_id.clone()
    };
    let resource = format!(
        "native messaging host for {effective_id} — writes browser manifests (and registry keys on Windows); the id was chosen by the caller of this endpoint"
    );
    let public = shared
        .request_approval(
            "native-install",
            "native-install",
            vec!["getwort-native-install".to_string(), extension_id.clone()],
            Vec::new(),
            resource,
        )
        .map_err(ApiError::from_message)?;
    Ok(Json(json!({
        "pending": true,
        "approvalId": public.id,
        "extensionId": extension_id,
        "action": public.action,
        "resource": public.resource,
        "expiresMs": public.expires_ms,
        "message": "Nothing is written until you approve this in the Approvals dock.",
    })))
}

/// Remove the manifests this app wrote. An uninstaller that leaves them behind
/// leaves a browser launching a path that no longer exists.
pub(crate) async fn native_uninstall(
    State(shared): State<Arc<Shared>>,
) -> Result<Json<Value>, ApiError> {
    match crate::native::uninstall() {
        Ok(report) => {
            shared.log(
                "info",
                format!(
                    "native messaging host uninstalled ({} removed, {} failed)",
                    report.removed.len(),
                    report.failed.len()
                ),
            );
            Ok(Json(json!(report)))
        }
        Err(error) => Err(ApiError::bad_request(error.to_string())),
    }
}

/// Repair the browser integration from the app: rewrite the manifests this
/// machine *already has* so their path and id list match this build, and on
/// Windows refresh the registry keys alongside them. Never creates a
/// registration — that is the Approvals dock's job (A6) or the host CLI's.
pub(crate) async fn native_repair() -> Result<Json<Value>, ApiError> {
    let done = crate::native::ensure();
    Ok(Json(json!({ "repaired": done })))
}
