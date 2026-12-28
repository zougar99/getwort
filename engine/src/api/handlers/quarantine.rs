//! Quarantine management, Issue #56 / R-10.
//!
//! GET  /api/quarantine         — every entry the store holds, corrupt ones
//!                                included (hidden corruption helps nobody)
//! POST /api/quarantine         — the user moved a finished download's file in;
//!                                the path is resolved server-side from the
//!                                download record, never accepted from the wire
//! POST /api/quarantine/verify  — re-hash one entry against its manifest
//! POST /api/quarantine/restore — move one entry back out; the destination must
//!                                not exist (create-new), or the original path is
//!                                used when its directory still exists
//! POST /api/quarantine/delete  — permanently delete one entry
//!
//! Nothing here is automatic. Every mutation is a human decision arriving from
//! the UI; there is no threshold, no background task and no "helpful" cleanup.

use std::sync::{Mutex, OnceLock};

use crate::api::prelude::*;
use crate::quarantine;

/// Mutations are serialized: a double-clicked Restore must not race a Delete.
fn decisions() -> &'static Mutex<()> {
    static GATE: OnceLock<Mutex<()>> = OnceLock::new();
    GATE.get_or_init(|| Mutex::new(()))
}

pub(crate) async fn list_quarantine(State(shared): State<Arc<Shared>>) -> Json<Value> {
    Json(json!({ "entries": quarantine::list_in(&shared.data_dir) }))
}

/// `{ "downloadId": "…" }` — move a finished file into the store.
///
/// The file's location comes from the download record, so this endpoint cannot
/// be used to move an arbitrary path out from under another process.
pub(crate) async fn quarantine_download(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let id = body
        .get("downloadId")
        .and_then(|value| value.as_str())
        .ok_or_else(|| ApiError::bad_request("downloadId is required"))?
        .to_string();
    let download = shared
        .get(&id)
        .ok_or_else(|| ApiError::not_found("Download not found"))?;
    if download.status != crate::types::Status::Completed {
        return Err(ApiError::bad_request("only a completed download can be quarantined"));
    }
    if download.file_path.is_empty() {
        return Err(ApiError::bad_request("there is no finished file on record for this download"));
    }

    let source = PathBuf::from(&download.file_path);
    let reason = match &download.scan {
        Some(crate::types::ScanVerdict::Infected { .. }) => "antivirus",
        _ => "user",
    }
    .to_string();
    let detail = match &download.scan {
        Some(crate::types::ScanVerdict::Infected { detail }) => Some(detail.clone()),
        _ => None,
    };

    let _decision = decisions().lock().unwrap_or_else(|error| error.into_inner());
    let entry = quarantine::quarantine_in(&shared.data_dir, &source, &reason, detail, Some(download.id.clone()))
        .map_err(ApiError::bad_request)?;
    Ok(Json(json!({ "ok": true, "entry": entry })))
}

/// `{ "id": "…" }` — re-hash the stored bytes against the manifest.
pub(crate) async fn verify_quarantine(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let id = body
        .get("id")
        .and_then(|value| value.as_str())
        .ok_or_else(|| ApiError::bad_request("id is required"))?
        .to_string();
    let integrity = quarantine::verify_in(&shared.data_dir, &id).map_err(ApiError::bad_request)?;
    Ok(Json(json!({ "ok": true, "integrity": integrity })))
}

/// `{ "id": "…", "dest"?: "/absolute/path" }` — restore one entry.
///
/// The destination is never overwritten; without one the original path is used,
/// and only when its directory still exists.
pub(crate) async fn restore_quarantine(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let id = body
        .get("id")
        .and_then(|value| value.as_str())
        .ok_or_else(|| ApiError::bad_request("id is required"))?
        .to_string();
    let dest = body
        .get("dest")
        .and_then(|value| value.as_str())
        .map(PathBuf::from);
    let _decision = decisions().lock().unwrap_or_else(|error| error.into_inner());
    let restored = quarantine::restore_in(&shared.data_dir, &id, dest.as_deref()).map_err(ApiError::bad_request)?;
    Ok(Json(json!({ "ok": true, "path": restored.to_string_lossy().to_string() })))
}

/// `{ "id": "…" }` — delete one entry permanently.
pub(crate) async fn delete_quarantine(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let id = body
        .get("id")
        .and_then(|value| value.as_str())
        .ok_or_else(|| ApiError::bad_request("id is required"))?
        .to_string();
    let _decision = decisions().lock().unwrap_or_else(|error| error.into_inner());
    quarantine::delete_in(&shared.data_dir, &id).map_err(ApiError::bad_request)?;
    Ok(Json(json!({ "ok": true, "id": id })))
}
