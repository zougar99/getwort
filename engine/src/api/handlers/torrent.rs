//! The torrent engine's start/stop and status.
//!
//! Separate module because it is the one part of the API that needs an external
//! engine to be useful; it degrades to an explicit error when that is absent.

use crate::api::prelude::*;

/// A magnet link or a .torrent file, handed to the sidecar.
pub(crate) async fn torrent_start(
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

pub(crate) async fn torrent_status() -> Result<Json<Value>, ApiError> {
    Ok(Json(crate::torrent::status()))
}

pub(crate) async fn torrent_stop() -> Result<Json<Value>, ApiError> {
    crate::torrent::stop();
    Ok(Json(crate::torrent::status()))
}
