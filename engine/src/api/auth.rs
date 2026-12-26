//! Who may call the API, and what a browser is allowed to know about the
//! credentials.
//!
//! Split out of `api.rs` in Stage 1 (#34) so that the authentication rules and the
//! redaction rules are in one file each, reviewed together, and cannot drift into
//! a handler that forgets them.

use std::sync::Arc;

use axum::extract::State;
use axum::http::header;
use axum::response::IntoResponse;
use serde_json::{json, Value};

use crate::manager::Shared;

/// Optional API token. The UI sends it as `Authorization: Bearer …` (or
/// `?token=` for EventSource, which cannot set headers).
pub(super) async fn require_token(
    State(shared): State<Arc<Shared>>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let token = shared.settings().api_token;
    if token.trim().is_empty() {
        return next.run(request).await;
    }
    let path = request.uri().path().to_string();
    // Health is how a client discovers the engine, and pairing is how it gets a
    // token in the first place: both have to stay reachable without one.
    if !path.starts_with("/api/") || path == "/api/health" || path == "/api/pair" {
        return next.run(request).await;
    }

    let header_ok = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .map(|value| {
            value
                .strip_prefix("Bearer ")
                .map(|rest| rest.trim() == token.trim())
                .unwrap_or(false)
        })
        .unwrap_or(false);
    let query_ok = request.uri().query().map(|query| {
        query.split('&').any(|pair| {
            matches!(
                pair.split_once('='),
                Some(("token", value)) if value == token.trim()
            )
        })
    }).unwrap_or(false);

    if header_ok || query_ok {
        return next.run(request).await;
    }

    let mut response = Json(json!({ "error": "Missing or wrong API token" })).into_response();
    *response.status_mut() = StatusCode::UNAUTHORIZED;
    response
}



#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_window_has_no_seconds_left() {
        assert_eq!(pairing_seconds_left(0, 1_000), 0);
        assert_eq!(pairing_seconds_left(1_000, 1_000), 0);
        assert_eq!(pairing_seconds_left(999, 1_000), 0);
    }

    #[test]
    fn a_open_window_rounds_up() {
        // Rounded up, so "1 second left" never reads as "0, gone".
        assert_eq!(pairing_seconds_left(1_001, 1_000), 1);
        assert_eq!(pairing_seconds_left(1_999, 1_000), 1);
        assert_eq!(pairing_seconds_left(2_000, 1_000), 1);
        assert_eq!(pairing_seconds_left(2_001, 1_000), 2);
        assert_eq!(pairing_seconds_left(1_000_000, 0), 1_000);
    }
}
