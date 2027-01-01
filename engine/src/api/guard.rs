//! Who a request is addressed to, and which origins may read the answer.
//!
//! Every function here is a decision about *identity*: the `Host`/`Origin` gate
//! (audit finding S2), the extension-only CORS grant, and the scheme allow-list.
//! No handler is reachable before these have run — they are layered outermost in
//! `mod.rs`, and a request for a foreign hostname never reaches routing at all.

use crate::api::prelude::*;

/// Host / Origin gate — audit finding S2 (Stage 2A), step P1.
///
/// The engine answers on loopback, and until this existed it never asked *who*
/// the request was addressed to. A page on `evil.example` that resolves its own
/// name to `127.0.0.1` (DNS rebinding) arrives with `Host: evil.example`, which
/// no browser lets a script forge — so refusing a foreign authority kills the
/// drive-by path without needing a token to be set. That is why this gate ships
/// before any default changes: it protects an engine that is still open (S1).
///
/// Deliberately *not* a full CSRF story: a page that fetches `http://127.0.0.1:PORT`
/// literally sends `Host: 127.0.0.1`, which is this engine's own address. It is
/// refused for any request that also carries a foreign `Origin`, and the
/// response is unreadable cross-origin (no CORS grant), but a blind write from
/// such a page is only fully closed by P7 (token on by default).
pub(crate) async fn require_local_authority(
    State(shared): State<Arc<Shared>>,
    request: Request<Body>,
    next: Next,
) -> Response {
    let allow_lan = shared.settings().allow_lan;

    if let Some(host) = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
    {
        if !authority_ok(host, allow_lan) {
            shared.log("warn", format!("refused request for host {host}"));
            return refuse("Host");
        }
    }

    let paired = shared.settings().paired_extension_origin;
    if let Some(origin) = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
    {
        if !origin_ok(origin, allow_lan, &paired) {
            shared.log("warn", format!("refused request from origin {origin}"));
            return refuse("Origin");
        }
    }

    next.run(request).await
}

pub(crate) fn refuse(what: &str) -> Response {
    let mut response = Json(json!({
        "error": format!("{what} is not this engine's address"),
    }))
    .into_response();
    *response.status_mut() = StatusCode::FORBIDDEN;
    response
}

/// The host part of a `Host` header: `localhost:8080` → `localhost`,
/// `[::1]:8080` → `::1`, `127.0.0.1` → `127.0.0.1`.
pub(crate) fn host_part(authority: &str) -> &str {
    let authority = authority.trim();
    if let Some(rest) = authority.strip_prefix('[') {
        return rest.split(']').next().unwrap_or("");
    }
    // A bare IPv6 literal (`::1`) has several colons and no port to strip.
    if authority.matches(':').count() > 1 {
        return authority;
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => host,
        _ => authority,
    }
}

pub(crate) fn is_loopback_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("localhost") || name == "127.0.0.1" || name == "::1"
}

/// A private or link-local literal: the addresses `allowLan` actually exposes
/// the engine on. Kept separate from the rebinding check because a hostname is
/// never one of these, and rebinding needs a hostname.
pub(crate) fn is_private_literal(name: &str) -> bool {
    match name.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(v4)) => {
            v4.is_private() || v4.is_loopback() || v4.is_link_local()
        }
        Ok(std::net::IpAddr::V6(v6)) => {
            // fc00::/7 is the IPv6 unique-local block; std has no helper for it.
            v6.is_loopback() || (v6.octets()[0] & 0xfe) == 0xfc
        }
        Err(_) => false,
    }
}

pub(crate) fn authority_ok(host: &str, allow_lan: bool) -> bool {
    let name = host_part(host);
    if is_loopback_name(name) {
        return true;
    }
    // LAN mode is opt-in and already gated on TLS by decision O-2; until then a
    // peer reaching the engine by IP has to be allowed by literal, not by name.
    allow_lan && is_private_literal(name)
}

pub(crate) fn origin_ok(origin: &str, allow_lan: bool, paired_extension_origin: &str) -> bool {
    let origin = origin.trim();
    if origin.is_empty() {
        return true;
    }
    // The extension itself. Browsers set this; a web page cannot fake it — but
    // *any* extension on the machine could mint the same scheme, so once a
    // pair has recorded the exact origin, only it is served. Before then (or
    // for extensions that never send one) the scheme prefix stands, and the
    // residual risk is documented in the audit instead of hidden here.
    let is_extension = origin.starts_with("chrome-extension://")
        || origin.starts_with("moz-extension://")
        || origin.starts_with("safari-web-extension://");
    if is_extension {
        let paired = paired_extension_origin.trim();
        if paired.is_empty() {
            return true;
        }
        return origin.trim_end_matches('/') == paired;
    }
    // The Tauri shell: it loads the UI from the engine's own URL, and on Windows
    // the custom protocol origin is `tauri.localhost`.
    if origin == "tauri://localhost"
        || origin == "http://tauri.localhost"
        || origin == "https://tauri.localhost"
    {
        return true;
    }
    // Same-origin fetches from the desktop UI.
    if let Some(rest) = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
    {
        let name = host_part(rest.split('/').next().unwrap_or(""));
        if is_loopback_name(name) {
            return true;
        }
        if allow_lan && is_private_literal(name) {
            return true;
        }
    }
    false
}

pub(crate) async fn allow_extensions(request: Request<Body>, next: Next) -> Response {
    let origin = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    let allowed = origin.starts_with("chrome-extension://")
        || origin.starts_with("moz-extension://")
        || origin.starts_with("safari-web-extension://");

    if allowed && request.method() == Method::OPTIONS {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::NO_CONTENT;
        apply_cors(response.headers_mut(), &origin);
        return response;
    }

    let mut response = next.run(request).await;
    if allowed {
        apply_cors(response.headers_mut(), &origin);
    }
    response
}

pub(crate) fn apply_cors(headers: &mut axum::http::HeaderMap, origin: &str) {
    let Ok(origin) = origin.parse() else {
        return;
    };
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        header::HeaderValue::from_static("GET, POST, PATCH, DELETE, OPTIONS"),
    );
    // `authorization` has to be listed: the extension sends the paired token as
    // `Authorization: Bearer …`, which is not a CORS-safelisted header, so the
    // browser preflight asks for it. Omitting it made every call fail with a
    // CORS error the moment a token was set in Settings -> Security.
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        header::HeaderValue::from_static("content-type, authorization"),
    );
    headers.insert(
        header::ACCESS_CONTROL_MAX_AGE,
        header::HeaderValue::from_static("600"),
    );
}
