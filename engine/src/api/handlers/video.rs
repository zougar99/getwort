//! Video probing, muxing and the ffmpeg tool checks.
//!
//! Long work is delegated to the video module; the handler reports what it said.

use crate::api::prelude::*;

/// What is behind a page, according to `yt-dlp` — the first half of a video
/// download. `available: false` with a readable `error` is a valid answer: the
/// binary is optional and the UI has to say so instead of breaking.
pub(crate) async fn video_probe(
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
pub(crate) async fn video_add(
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

/// Combine a video-only download with an audio-only one.
///
/// This is the half of "video support" that a page with split streams needs:
/// 1080p arrives as two files everywhere except in the players that remux them.
/// ffmpeg does the remux, `-c copy` means no re-encode, and when ffmpeg is not
/// on this machine the answer says so instead of half-finishing a file.
pub(crate) async fn tool_mux(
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
pub(crate) async fn tool_check(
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
pub(crate) async fn tool_cleanup(State(shared): State<Arc<Shared>>) -> Json<Value> {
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
