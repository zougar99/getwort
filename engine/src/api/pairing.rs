//! Pairing: the one route that hands out the API token.
//!
//! Split out of `api.rs` in Stage 1 (#34). Everything about the code's lifetime —
//! the rate limit, the window, the single-use rotation — is here or in
//! `manager.rs`, not spread across handlers.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};

use super::auth::pairing_seconds_left;
use super::ApiError;
use crate::manager::Shared;

/// `chrome-extension://abc` (optionally with a trailing slash and path) → the
/// bare `scheme://host` origin, or `None` for anything else. Pairing is the one
/// moment the browser names itself, so this is where the pin is learned — not a
/// place to be liberal.
pub(crate) fn normalise_extension_origin(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let (scheme, rest) = trimmed.split_once("://")?;
    if !matches!(scheme, "chrome-extension" | "moz-extension" | "safari-web-extension") {
        return None;
    }
    let host = rest.split('/').next().unwrap_or_default();
    if host.is_empty() || host.contains('@') || host.contains(':') {
        return None;
    }
    if !host.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    Some(format!("{scheme}://{host}"))
}

pub(super) async fn pair(State(shared): State<Arc<Shared>>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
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
    // If the extension told us its exact origin, pin it: the Host/Origin gate
    // stops serving every `chrome-extension://*` and serves only this one.
    // Older extensions send no origin; they pair as before and the gate falls
    // back to the legacy prefix until one of them records it.
    if let Some(origin) = body.get("origin").and_then(|value| value.as_str()) {
        let origin = normalise_extension_origin(origin);
        match origin {
            Some(origin) => {
                let _ = shared.update_settings(&json!({ "pairedExtensionOrigin": origin }));
                shared.log("info", format!("paired extension origin recorded: {origin}"));
            }
            None => shared.log("warn", "the extension sent an unusable origin; it was not recorded".to_string()),
        }
    }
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


