//! LAN send: peer discovery and a one-shot transfer to another device.
//!
//! Opt-in only. `lan_status` reports why it is off when it is off; nothing here
//! opens a listener implicitly.

use crate::api::prelude::*;

/// Is the LocalSend receiver on, and where do files land?
pub(crate) async fn lan_status() -> Result<Json<Value>, ApiError> {
    Ok(Json(crate::localsend::status()))
}

/// Start receiving files from a phone.
///
/// Off unless asked for, and the answer says what it is: `protocol: "http"`
/// means the phone will show its unencrypted warning, which is the truth. A PIN
/// turns "anyone on this network" into "anyone who knows six digits".
pub(crate) async fn lan_start(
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
pub(crate) async fn lan_send(Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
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

pub(crate) async fn lan_stop() -> Result<Json<Value>, ApiError> {
    crate::localsend::stop();
    Ok(Json(crate::localsend::status()))
}
