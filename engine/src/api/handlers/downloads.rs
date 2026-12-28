//! The download collection: create, read, act on, delete, import and export.
//!
//! Every mutation goes through `Shared.manager`, which owns the lock and the
//! `Store`; nothing here writes a file itself.

use crate::api::prelude::*;
use super::ingest::{parse_aria2_input, parse_getwort_export, parse_metalink};

pub(crate) async fn list_downloads(State(shared): State<Arc<Shared>>) -> Json<Value> {
    Json(json!({ "downloads": shared.list(), "stats": shared.stats() }))
}

pub(crate) async fn get_download(
    State(shared): State<Arc<Shared>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    shared
        .get(&id)
        .map(|download| Json(json!(download)))
        .ok_or_else(|| ApiError::not_found("Download not found"))
}

pub(crate) async fn create_download(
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
    if let Some(dir) = &dir {
        // SEC-05 / A3: an armed confinement (approvedDownloadRoots non-empty)
        // refuses destinations outside the approved roots. Unarmed = the
        // documented open gate; never silent — the verdict says which.
        let settings = shared.settings();
        let verdict = crate::policy::Policy::decide(
            crate::policy::Action::RetargetDir,
            &crate::policy::Context {
                principal: crate::policy::Principal::User,
                resource: "download",
                destination: Some(std::path::Path::new(dir)),
                approved_roots: &settings.approved_download_roots,
                automation_rule_ok: false,
            },
        );
        if let crate::policy::Verdict::Deny { reason } = verdict {
            shared.log("warn", format!("policy.denied retarget-dir: {reason} ({dir:?})"));
            shared.toast(&format!("Destination refused — {reason}"), "error");
            return Err(ApiError::bad_request(format!(
                "destination refused: {reason}"
            )));
        }
    }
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
pub(crate) async fn capture_download(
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
pub(crate) async fn set_download_target(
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

pub(crate) async fn delete_download(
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

pub(crate) async fn download_action(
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

pub(crate) async fn bulk_action(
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

/// Portable copy of the download list (settings-free), for backup or moving to
/// another machine.
pub(crate) async fn export_downloads(State(shared): State<Arc<Shared>>) -> Json<Value> {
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

pub(crate) async fn import_downloads(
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
