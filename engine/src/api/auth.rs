//! Who may call the API, and what a browser is allowed to know about the
//! credentials.
//!
//! Split out of `api.rs` in Stage 1 (#34) so that the authentication rules and the
//! redaction rules are in one file each, reviewed together, and cannot drift into
//! a handler that forgets them.

use std::sync::Arc;

use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use serde_json::{json, Value};

use crate::manager::Shared;

/// SEC-14: the most verbose a denial ever gets is one toast a minute per
/// process. A failed check is always logged; the UI hears about it too, but a
/// port scanner must not turn the toast area into its own billboard.
static LAST_AUTH_TOAST_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Optional API token. The UI sends it as `Authorization: Bearer …`. The event
/// stream cannot set a header, so it trades the Bearer for a single-use,
/// 30-second ticket (`POST /api/events/ticket`) and sends that as `?ticket=`.
/// The API token itself is never accepted in a query string (F-07b / #63).
///
/// SEC-01 / P7: while `authRequired` is off (the default until the P7
/// compatibility matrix passes and the flip is explicitly authorized) an empty
/// token means an open loopback engine — that is the documented gate state.
/// Once it is on, every `/api` call except the redacted discovery surface
/// requires the Bearer, an install with no token gets one minted at start, and
/// the unsigned engine stops authenticating everyone by default.
pub(super) async fn require_token(
    State(shared): State<Arc<Shared>>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let settings = shared.settings();
    let token = settings.api_token.clone();
    let mandatory = settings.auth_required;
    let path = request.uri().path().to_string();
    let is_read = matches!(
        request.method(),
        &axum::http::Method::GET | &axum::http::Method::HEAD | &axum::http::Method::OPTIONS
    );

    // Discovery surface, open in every mode: health is how a client finds the
    // engine, and pairing is how it gets a token in the first place. The
    // redacted settings view is the pairing flow's own read (credentials are
    // stripped) — the F-20 baseline and the Settings screen depend on it.
    if !path.starts_with("/api/")
        || path == "/api/health"
        || path == "/api/pair"
        || (path == "/api/settings" && is_read)
    {
        return next.run(request).await;
    }

    // A Bearer in the header authenticates any mode. A ticket authenticates
    // only the event stream's own GET — it can never authorize a mutation or
    // any other route (F-07b tightening).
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
        .unwrap_or(false)
        // An empty-token legacy engine has no credential to present or check.
        && !token.trim().is_empty();
    let ticket_ok = is_read && path == "/api/events" && request.uri().query().map(|query| {
        query.split('&').any(|pair| match pair.split_once('=') {
            Some(("ticket", value)) => shared.consume_event_ticket(value),
            _ => false,
        })
    }).unwrap_or(false);

    if mandatory {
        // Everything else under /api — reads included — needs the Bearer;
        // the ticket helps the stream and nothing else.
        if header_ok || ticket_ok {
            return next.run(request).await;
        }
    } else {
        if token.trim().is_empty() {
            return next.run(request).await;
        }
        if header_ok || ticket_ok {
            return next.run(request).await;
        }
    }

    log::warn!("auth.denied {path} (mandatory={mandatory})");
    let now = crate::util::now_ms();
    let previous = LAST_AUTH_TOAST_MS.load(std::sync::atomic::Ordering::Relaxed);
    if now.saturating_sub(previous) >= 60_000
        && LAST_AUTH_TOAST_MS
            .compare_exchange(
                previous,
                now,
                std::sync::atomic::Ordering::Relaxed,
                std::sync::atomic::Ordering::Relaxed,
            )
            .is_ok()
    {
        shared.toast(
            "A call to the engine was refused (missing or wrong API token)",
            "error",
        );
    }
    let mut response = Json(json!({ "error": "Missing or wrong API token" })).into_response();
    *response.status_mut() = StatusCode::UNAUTHORIZED;
    response
}



/// Whole seconds left on a pairing window, rounded up; 0 when it is closed.
pub(crate) fn pairing_seconds_left(expires_at: u64, now: u64) -> u64 {
    if crate::manager::pairing_expired(expires_at, now) {
        return 0;
    }
    let left = expires_at.saturating_sub(now);
    (left + 999) / 1000
}

/// The settings a browser may see: the whole struct minus the two credentials.
///
/// `skip_serializing` on the fields would break `state.json`, which has to keep
/// them; emptying them would leave a `""` that reads like "no token set". So the
/// keys are removed from the response and `security` carries the facts instead
/// (audit S3, chain C4).
pub(crate) fn redacted_settings(shared: &Shared) -> Value {
    crate::types::settings_for_client(&shared.settings())
}

/// What a browser is allowed to know about the credentials: that they exist, and
/// how long a pairing window has left — never the values.
pub(crate) fn security_summary(shared: &Shared) -> Value {
    let settings = shared.settings();
    let now = crate::util::now_ms();
    let has_code = !settings.pairing_code.trim().is_empty();
    json!({
        "tokenRequired": !settings.api_token.trim().is_empty(),
        "pairing": has_code && !crate::manager::pairing_expired(settings.pairing_expires_at, now),
        "pairingExpiresIn": pairing_seconds_left(settings.pairing_expires_at, now),
    })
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
