//! Hugging Face repository browsing and download.
//!
//! Network calls happen in a blocking task; the handler only shapes the answer.

use crate::api::prelude::*;

/// Sockets held per host right now and the limit in force (`hosts.rs`), so the
/// UI can show what a server actually allows instead of guessing.
/// A Hugging Face repository, listed so a file can be chosen.
///
/// `?input=hf:owner/repo` lists the files; `?input=hf:owner/repo/file.gguf`
/// answers for that one file. The tree call is what makes gated repositories
/// work, because that is where the token is actually needed.
pub(crate) async fn hf_files(
    State(shared): State<Arc<Shared>>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let settings = shared.settings();
    let hf_token = crate::secrets::get(crate::secrets::HF_TOKEN).unwrap_or_default();
    let input = query.get("input").cloned().unwrap_or_default();
    let target = crate::hf::parse(&input).map_err(ApiError::bad_request)?;

    let entries =
        crate::hf::fetch_tree(&shared.client(), &target, &settings.hf_mirror, &hf_token)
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
        "gated": hf_token.trim().is_empty() && entries.is_empty(),
        "file": file,
        "files": entries,
    })))
}

/// Queue one file from a repository. The Hub's published SHA-256 becomes the
/// download's checksum, so the bytes are verified by the normal finish path.
pub(crate) async fn hf_add(
    State(shared): State<Arc<Shared>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let settings = shared.settings();
    let hf_token = crate::secrets::get(crate::secrets::HF_TOKEN).unwrap_or_default();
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
    let known = crate::hf::fetch_tree(&shared.client(), &target, &settings.hf_mirror, &hf_token)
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
            headers: crate::hf::download_headers(&hf_token),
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
