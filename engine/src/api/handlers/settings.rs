//! Settings, free space, the folder picker and "open in file manager".
//!
//! Settings are read through `auth::redacted_settings`: the API can change a
//! secret but never echoes one back.

use crate::api::prelude::*;

pub(crate) async fn get_settings(State(shared): State<Arc<Shared>>) -> Json<Value> {
    Json(json!({
        "settings": redacted_settings(&shared),
        "security": security_summary(&shared),
    }))
}

pub(crate) async fn patch_settings(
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
pub(crate) async fn folder_space(
    State(shared): State<Arc<Shared>>,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let roots = shared.settings().approved_download_roots.clone();
    let requested = params
        .get("path")
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| {
            // Armed with no explicit path: probe the first usable approved
            // root rather than the unconfined download dir.
            if roots.is_empty() {
                shared.settings().download_dir
            } else {
                roots
                    .iter()
                    .find(|root| std::path::Path::new(root.as_str()).is_dir())
                    .cloned()
                    .unwrap_or_else(|| shared.settings().download_dir)
            }
        });
    if !roots.is_empty() {
        match crate::policy::confine(std::path::Path::new(&requested), &roots) {
            crate::policy::Confinement::Inside(_) => {}
            _ => {
                return Err(ApiError::new(
                    StatusCode::FORBIDDEN,
                    "that folder is outside the approved download roots",
                ))
            }
        }
    }
    // A folder that does not exist yet borrows its parent's numbers.
    let mut probe = std::path::PathBuf::from(&requested);
    while !probe.exists() {
        match probe.parent() {
            Some(parent) if parent != probe.as_path() => probe = parent.to_path_buf(),
            _ => break,
        }
    }
    let (free, total) = crate::config::disk_space(&probe.to_string_lossy());
    Ok(Json(json!({ "path": requested, "free": free, "total": total })))
}

pub(crate) async fn browse(
    State(shared): State<Arc<Shared>>,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let target = params
        .get("path")
        .cloned()
        .unwrap_or_default()
        .trim()
        .to_string();
    let roots = shared.settings().approved_download_roots.clone();

    if target.is_empty() && !roots.is_empty() {
        // Armed: the picker defaults to the first usable approved root
        // instead of the user's whole home directory.
        let usable = roots.iter().find(|root| std::path::Path::new(root.as_str()).is_dir());
        let Some(usable) = usable else {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "no approved download root is usable on this system",
            ));
        };
        let path = PathBuf::from(usable);
        let parent = path
            .parent()
            .map(|parent| parent.to_string_lossy().to_string());
        return Ok(Json(json!({
            "path": path.to_string_lossy(),
            "parent": parent,
            "dirs": list_dirs(&path),
        })));
    }

    if !target.is_empty() && !roots.is_empty() {
        match crate::policy::confine(std::path::Path::new(&target), &roots) {
            crate::policy::Confinement::Inside(_) => {}
            _ => {
                return Err(ApiError::new(
                    StatusCode::FORBIDDEN,
                    "that folder is outside the approved download roots",
                ))
            }
        }
    }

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

pub(crate) fn list_dirs(path: &Path) -> Vec<Value> {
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

pub(crate) async fn open_path(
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
                let settings = shared.settings();
                let verdict = crate::policy::Policy::decide(
                    crate::policy::Action::OpenPath,
                    &crate::policy::Context {
                        principal: crate::policy::Principal::User,
                        resource: path,
                        destination: Some(std::path::Path::new(path)),
                        approved_roots: &settings.approved_download_roots,
                        automation_rule_ok: false,
                    },
                );
                match verdict {
                    crate::policy::Verdict::Deny { reason } => {
                        shared.log("warn", format!("policy.denied open-path: {reason} ({path:?})"));
                        shared.toast(&format!("Path refused — {reason}"), "error");
                        return Err(ApiError::bad_request(format!("path refused: {reason}")));
                    }
                    _ => crate::manager::open_external(path),
                }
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
