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


