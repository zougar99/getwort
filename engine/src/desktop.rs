//! The desktop shell's bridge to its own window — and the one thing it refuses.
//!
//! The engine stopped publishing the API token and the pairing code over HTTP
//! (audit S3/C4): any page on the machine could read them off `/api/state`. The
//! desktop shell therefore hands its own webview the values **in-process**. The API
//! token is no longer one of them: the window's requests go through the shell's
//! `api_request` command and its events arrive on the shell's own channel, so the
//! document is given no token to hold. The pairing code still travels in the
//! initialisation script, because it is shown to the user.
//!
//! That trade has one hazard, and this module is where it is answered: an
//! initialisation script is injected into every document the webview loads, so a
//! window that can navigate to `https://evil.example` would hand that page the
//! token. A webview pointed at the engine is a webview that must not leave it.
//!
//! So two functions, both pure and both tested here rather than in the shell:
//!
//! * [`shell_init_script`] builds the script, and escapes every value as a JS
//!   string literal — a token pasted by hand may contain quotes, backslashes or
//!   `</script>`, and none of them may end the block early.
//! * [`navigation_allowed`] is the guard: only the engine's own origin (and its
//!   `localhost` spelling), plus `about:blank` and `tauri://localhost`, may load
//!   in that window.
//!
//! What is *not* proven here: that the shell actually calls the guard, and that a
//! real webview behaves as documented. There is no display in the environment
//! this was written in, so those stay **Blocked** — see
//! `docs/architecture/DESKTOP-BRIDGE.md`.

use crate::types::Settings;

/// What the shell hands its window, in both shapes it hands it: the
/// initialisation script (first paint) and the `pairing_secrets` IPC command
/// (after the user rotates a token or a code).
///
/// One struct for both, because two shapes that drift are two chances for the
/// page to read `undefined` where a token should be. `camelCase` on the wire is
/// what `web/src/desktop.ts` already expects.
#[derive(Clone, Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellCredentials {
    pub api_token: String,
    pub pairing_code: String,
    pub pairing_expires_at: u64,
}

impl ShellCredentials {
    pub fn from_settings(settings: &Settings) -> ShellCredentials {
        ShellCredentials {
            api_token: settings.api_token.clone(),
            pairing_code: settings.pairing_code.clone(),
            pairing_expires_at: settings.pairing_expires_at,
        }
    }
}

/// A JS string literal for `value`, with everything that could end the block or
/// break out of the literal escaped.
///
/// The values are a hex token and a short code, but the token can be pasted by
/// hand, so quotes and control characters are handled rather than assumed away.
pub fn js_string(value: &str) -> String {
    let mut out = String::from("\"");
    for character in value.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            // A literal `</script>` or `<` would end the injected block early.
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            // U+2028/U+2029 terminate a line for a JS parser but not for HTML.
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            other if (other as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", other as u32)),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// The script the shell injects before the page loads.
///
/// A frozen object with the pairing code and its deadline — and, since the API
/// transport moved in process, **no token**. Frozen so a page (or an injected
/// snippet on a page that should not be there) cannot reassign it and have a later
/// reader trust the replacement.
pub fn shell_init_script(settings: &Settings) -> String {
    let credentials = ShellCredentials::from_settings(settings);
    // No token. Every request the page makes goes through `api_request` and the
    // shell adds the token in process (`proxied_request`), and every event arrives
    // over the shell's channel (`relay_events`) — so nothing in the document needs
    // it. The pairing code stays: it is shown to the user, and it is not the
    // credential this change is about.
    //
    // The consequence is deliberate and worth stating: in a shell whose IPC has
    // failed, the page's fallback to HTTP now has no token and reports a 401
    // instead of quietly carrying a credential. A shell that cannot proxy is a
    // shell that must be restarted, and saying so is better than leaking.
    format!(
        "window.__GETWORT_SHELL__ = Object.freeze({{ pairingCode: {}, pairingExpiresAt: {}, shell: true }});",
        js_string(&credentials.pairing_code),
        credentials.pairing_expires_at
    )
}

/// The full script the shell injects: the engine's address, the transport flag, and
/// the pairing code.
///
/// All three assignments happen before the page's first script, so the UI knows
/// where the engine is, which transport to use, and what code to show — the app
/// used to discover the first by guessing a port and the second by asking the user
/// (audit S7). What it no longer learns is the API token.
///
/// The engine's address is only emitted when it is a loopback `http` origin. A
/// shell that somehow computed something else gets an empty string, and the UI
/// then falls back to same-origin requests rather than to a remote host.
pub fn bootstrap_script(settings: &Settings, engine_base: &str) -> String {
    let base = if loopback_http(engine_base) {
        engine_base.trim().to_string()
    } else {
        String::new()
    };
    // `__GETWORT_IPC__` tells the page the shell has the `api_request` command, so
    // every `/api/...` call goes through IPC and the page never needs a token. The
    // flag is written here, next to the command's home, rather than in the bundle:
    // a bundle that assumed the command existed would white-screen in a shell that
    // did not have it.
    format!(
        "window.__GETWORT_ENGINE__ = {};\nwindow.__GETWORT_IPC__ = true;\n{}",
        js_string(&base),
        shell_init_script(settings)
    )
}

/// Is this an `http` origin on the loopback interface?
fn loopback_http(url: &str) -> bool {
    match origin_of(url) {
        Some((scheme, host, _port)) => {
            scheme == "http" && matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1")
        }
        None => false,
    }
}

/// May the **shell's own** window load `target`?
///
/// With the interface served from the bundle, the window lives at
/// `tauri://localhost` (or `http://tauri.localhost` on Windows) and only talks to
/// the engine over `fetch`. Navigation is therefore allowed to the app itself and
/// to the engine — both are ours — and to nothing else.
pub fn shell_navigation_allowed(target: &str, engine_base: &str) -> bool {
    let trimmed = target.trim();
    if trimmed.eq_ignore_ascii_case("about:blank") {
        return true;
    }
    if let Some((scheme, host, _port)) = origin_of(trimmed) {
        if (scheme == "tauri" && host == "localhost") || (scheme == "http" && host == "tauri.localhost") {
            return true;
        }
    }
    navigation_allowed(trimmed, engine_base)
}

/// `scheme`, `host`, `port` — enough of a URL to compare origins, and nothing
/// that needs a full parser for the values a webview actually hands us.
fn origin_of(url: &str) -> Option<(String, String, u16)> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.trim().to_ascii_lowercase();
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    // `http://127.0.0.1:5178@evil.example/` parses to host `evil.example` in every
    // browser: userinfo ends at the *last* `@`, which is the trick this line
    // closes before it can be missed.
    let authority = match authority.rsplit_once('@') {
        Some((_, host)) => host,
        None => authority,
    };
    let (host, port) = if let Some(stripped) = authority.strip_prefix('[') {
        // `[::1]:5178`
        let (inside, after) = stripped.split_once(']')?;
        let port = after.strip_prefix(':').and_then(|value| value.parse().ok());
        (inside.to_string(), port)
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) if port.chars().all(|c| c.is_ascii_digit()) && !port.is_empty() => {
                (host.to_string(), port.parse().ok())
            }
            _ => (authority.to_string(), None),
        }
    };
    let default = match scheme.as_str() {
        "http" => 80,
        "https" => 443,
        _ => 0,
    };
    let host = host.trim().to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    Some((scheme, host, port.unwrap_or(default)))
}

/// May the shell's window load `target`, given that it was opened at
/// `engine_base`?
///
/// Yes only for the engine's own origin, its `localhost` spelling (the same
/// engine, a different name), and the two non-network documents a webview uses
/// for its own bookkeeping. Everything else — another port, another scheme,
/// another host — is refused, including the `userinfo@host` spelling that looks
/// like loopback and is not.
pub fn navigation_allowed(target: &str, engine_base: &str) -> bool {
    let trimmed = target.trim();
    if trimmed.eq_ignore_ascii_case("about:blank") {
        return true;
    }
    let Some(wanted) = origin_of(engine_base) else {
        // A shell that cannot parse its own URL must not open a window at all;
        // refusing here is the safe half of that.
        return false;
    };
    let Some((scheme, host, port)) = origin_of(trimmed) else {
        return false;
    };
    if scheme == "tauri" && host == "localhost" {
        return true;
    }
    if scheme != wanted.0 || port != wanted.2 {
        return false;
    }
    if host == wanted.1 {
        return true;
    }
    // `localhost` and `127.0.0.1` are the same engine bound to the same port;
    // `::1` likewise. A different *port* was already refused above.
    let loopback = |name: &str| matches!(name, "localhost" | "127.0.0.1" | "::1");
    loopback(&host) && loopback(&wanted.1)
}

// --------------------------------------------------------- the events, in process
//
// The interface is live: the engine pushes download progress, settings changes and
// toasts on `/api/events` (Server-Sent Events). The shell reads the stream with a
// Bearer header — `relay_events` does the reading and hands each frame to the
// window through Tauri's own event channel — so the document holds no credential
// for the stream. A plain browser tab cannot set a header, so it mints a
// short-lived, single-use ticket instead and never carries the token either
// (F-07b / #63).

/// Relay the engine's event stream, one SSE payload at a time, until it ends.
///
/// Returns `Ok(())` when the stream closed cleanly and `Err` when the engine could
/// not be reached — the shell reconnects on both, because an engine that restarted
/// is not an error the user should have to see. `on_event` receives the raw JSON of
/// one frame: parsing belongs to the page, which already has the types.
pub async fn relay_events<F>(base: &str, token: &str, mut on_event: F) -> Result<(), String>
where
    F: FnMut(&str),
{
    use futures_util::StreamExt;

    let origin = engine_origin(base)?;
    let client = reqwest::Client::builder()
        .build()
        .map_err(|error| format!("could not build an HTTP client: {error}"))?;
    // No timeout: this request is meant to stay open. A timeout here would turn a
    // quiet engine into a reconnect every sixty seconds.
    let mut request = client.get(format!("{origin}/api/events"));
    if !token.is_empty() {
        request = request.bearer_auth(token);
    }
    let response = request
        .send()
        .await
        .map_err(|error| format!("the event stream did not open: {error}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("the event stream answered {status}"));
    }

    let mut stream = response.bytes_stream();
    let mut pending = String::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| format!("the event stream broke: {error}"))?;
        pending.push_str(&String::from_utf8_lossy(&chunk));
        // Frames are separated by a blank line. A chunk can end mid-frame, so only
        // complete frames are dispatched and the rest stays in `pending`.
        while let Some(end) = pending.find("\n\n") {
            let frame: String = pending.drain(..end + 2).collect();
            if let Some(payload) = sse_payload(&frame) {
                on_event(&payload);
            }
        }
    }
    Ok(())
}

/// The id of a capture waiting for an answer — `Some(id)` only when `frame`
/// is a `download` event whose record still wants a target, else `None`.
///
/// This is the shell's cue to raise the window: it is deliberately narrower
/// than anything else the engine emits. A progress tick, a completion, a
/// probe re-announce for a row that already has a folder — none of them
/// carry `needsTarget: true`, and none of them may raise a window the user
/// is not expecting.
pub fn capture_waiting_id(frame: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(frame).ok()?;
    if value.get("type")?.as_str()? != "download" {
        return None;
    }
    let download = value.get("download")?;
    if !download.get("needsTarget")?.as_bool()? {
        return None;
    }
    download
        .get("id")?
        .as_str()
        .map(str::to_string)
        .filter(|id| !id.is_empty())
}

/// The id of a capture that no longer wants an answer — `Some(id)` when a
/// `download` frame reports `needsTarget: false` (the user answered "now" or
/// "later"), or when a `removed` frame names the row (it was deleted), else
/// `None`.
///
/// The shell pairs this with `capture_waiting_id` to know when to clear the
/// "a download is waiting" signal: answering flips the flag on the row, and a
/// removal drops the row entirely — either way the question is over.
pub fn capture_resolved_id(frame: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(frame).ok()?;
    match value.get("type")?.as_str()? {
        "download" => {
            let download = value.get("download")?;
            if download.get("needsTarget")?.as_bool()? {
                return None;
            }
            download
                .get("id")?
                .as_str()
                .map(str::to_string)
                .filter(|id| !id.is_empty())
        }
        "removed" => value
            .get("id")?
            .as_str()
            .map(str::to_string)
            .filter(|id| !id.is_empty()),
        _ => None,
    }
}

/// The `data:` lines of one SSE frame, joined with newlines.
///
/// `None` for a frame that carries no data: the engine opens the stream with a
/// comment (`: connected`) and a proxy may add keep-alives, and neither is an event.
fn sse_payload(frame: &str) -> Option<String> {
    let mut lines = Vec::new();
    for line in frame.lines() {
        if let Some(rest) = line.strip_prefix("data:") {
            lines.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
        }
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

// ------------------------------------------------------- the page's own requests
//
// The window used to reach its engine over HTTP, with the token injected into the
// document so the engine would answer. That is one credential too many in one
// place: the token had to be guarded against navigation because it lived in a page.
// The shell now answers the page's `/api/...` calls itself ([`proxied_request`],
// called from the Tauri `api_request` command) and adds the token in process, so
// the page holds none.
//
// What this module owns is the *policy* of that pipe, and the policy is small on
// purpose: loopback origins only, four methods, and a path that is a path. A shell
// command that forwarded whatever it was given would be a proxy for any page that
// could reach the IPC surface.

/// What the window gets back from [`proxied_request`].
///
/// Shaped like the `Response` fields the page reads (`status`, `text()`), so
/// `web/src/api.ts` keeps one error path for both transports.
#[derive(Clone, Debug, serde::Serialize)]
pub struct ApiReply {
    pub status: u16,
    pub body: String,
}

/// Send one of the window's requests to the engine, in process.
///
/// `base` is the origin the shell started the engine on; `token` is the engine's
/// own bearer token, read from the settings the shell owns and never handed to the
/// page. The engine's answer is returned verbatim — including a `401`, which is a
/// fact the caller must be able to see rather than an error to hide.
pub async fn proxied_request(
    base: &str,
    token: &str,
    method: &str,
    path: &str,
    body: Option<&str>,
) -> Result<ApiReply, String> {
    let origin = engine_origin(base)?;
    let method = allowed_method(method)?;
    check_path(path)?;

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .map_err(|error| format!("could not build an HTTP client: {error}"))?;

    let url: reqwest::Url = format!("{origin}{path}")
        .parse()
        .map_err(|error| format!("refused path {path:?}: {error}"))?;
    let mut request = client.request(method, url);
    if !token.is_empty() {
        request = request.bearer_auth(token);
    }
    if let Some(body) = body {
        if !body.is_empty() {
            request = request
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body.to_string());
        }
    }

    let response = request
        .send()
        .await
        .map_err(|error| format!("the engine did not answer: {error}"))?;
    let status = response.status().as_u16();
    let body = response
        .text()
        .await
        .map_err(|error| format!("the engine's answer could not be read: {error}"))?;
    Ok(ApiReply { status, body })
}

/// The origin this shell may proxy to: its own engine, on loopback, over `http`.
fn engine_origin(base: &str) -> Result<String, String> {
    let trimmed = base.trim().trim_end_matches('/');
    if !loopback_http(trimmed) {
        return Err(format!(
            "the shell proxies only to its own loopback engine, not {trimmed}"
        ));
    }
    Ok(trimmed.to_string())
}

/// The four methods the interface uses. A proxy that forwarded any verb would let a
/// page that reached the IPC surface send an `OPTIONS` or a `CONNECT` to the engine.
fn allowed_method(method: &str) -> Result<reqwest::Method, String> {
    match method.trim().to_ascii_uppercase().as_str() {
        "GET" => Ok(reqwest::Method::GET),
        "POST" => Ok(reqwest::Method::POST),
        "PATCH" => Ok(reqwest::Method::PATCH),
        "DELETE" => Ok(reqwest::Method::DELETE),
        other => Err(format!("the window may not send {other}")),
    }
}

/// A path, not a URL: no scheme, no authority, no traversal, no header injection.
fn check_path(path: &str) -> Result<(), String> {
    let bad = |why: &str| Err(format!("refused path {path:?}: {why}"));
    if path.is_empty() {
        return bad("it is empty");
    }
    if !path.starts_with('/') {
        return bad("it does not start with /");
    }
    if path.starts_with("//") || path.contains("://") {
        return bad("it carries an authority");
    }
    if path.contains("..") {
        return bad("it walks up the path");
    }
    if path.chars().any(|character| character.is_control() || character == ' ') {
        return bad("it carries a control character or a space");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(token: &str, code: &str) -> Settings {
        let mut settings = Settings::default();
        settings.api_token = token.to_string();
        settings.pairing_code = code.to_string();
        settings.pairing_expires_at = 1_700_000_000_000;
        settings
    }

    /// Count the quotes that a JS parser would see as delimiters: every `"` that
    /// is not escaped by a backslash.
    fn unescaped_quotes(script: &str) -> usize {
        let mut count = 0;
        let mut escaped = false;
        for character in script.chars() {
            match character {
                '\\' if !escaped => escaped = true,
                '"' if !escaped => {
                    count += 1;
                    escaped = false;
                }
                _ => escaped = false,
            }
        }
        count
    }

    #[test]
    fn a_pairing_code_that_tries_to_break_out_stays_inside_its_literal() {
        // The payload's text is allowed to appear — inside the string it is inert.
        // What must not happen is a quote that ends the literal and turns the rest
        // into code, so the assertion is on the *structure*: two delimiters (the
        // pairing code), never four.
        let hostile = "\"; window.pwned = 1; //";
        let script = shell_init_script(&settings("token-that-stays-home", hostile));
        assert_eq!(
            unescaped_quotes(&script),
            2,
            "the code may not close its own literal: {script}"
        );
        assert!(script.contains("\\\""), "the quote is escaped: {script}");
        assert_eq!(
            script.matches("pairingCode: ").count(),
            1,
            "one assignment, not two"
        );
        for key in ["pairingCode", "pairingExpiresAt", "shell"] {
            assert!(script.contains(key), "{key} survives");
        }
    }

    #[test]
    fn a_closing_script_tag_cannot_end_the_block() {
        let script = shell_init_script(&settings("", "</script><script>alert(1)</script>"));
        assert!(!script.contains("</script>"), "no raw end tag: {script}");
        assert!(!script.contains("<script>"), "no raw open tag either");
    }

    #[test]
    fn the_script_carries_the_values_and_nothing_url_shaped() {
        let script = shell_init_script(&settings("deadbeef", "WXYZ-9876"));
        // The token is *not* in the document any more: the shell adds it in process.
        assert!(!script.contains("deadbeef"), "the token reached the page: {script}");
        assert!(!script.contains("apiToken"), "no token field at all: {script}");
        assert!(script.contains("pairingCode: \"WXYZ-9876\""));
        assert!(script.contains("pairingExpiresAt: 1700000000000"));
        assert!(script.contains("Object.freeze"));
        assert!(script.contains("shell: true"));
        // The transition's safety property, stated as a test: the token is never
        // part of a URL, so it is never in a request line or an access log.
        assert!(!script.contains("?token="));
        assert!(!script.contains("#token"));
        assert!(!script.contains("http://"));
    }

    #[test]
    fn the_token_never_reaches_the_document() {
        // The claim Phase A makes, stated where it can be checked: whatever the
        // settings hold, the script the window receives contains no token.
        let long = "x".repeat(64);
        for token in ["deadbeef", "a b\"c", "\u{1}", long.as_str()] {
            let script = shell_init_script(&settings(token, "CODE-1"));
            assert!(!script.contains("apiToken"), "field present for {token:?}");
            assert!(!script.contains(token), "value present for {token:?}");
        }
    }

    #[test]
    fn the_ipc_shape_and_the_script_shape_agree() {
        let credentials = ShellCredentials::from_settings(&settings("tok", "CODE-1"));
        let json = serde_json::to_value(&credentials).expect("serde");
        assert!(json["apiToken"].is_string(), "camelCase, as desktop.ts reads it");
        assert_eq!(json["pairingCode"], "CODE-1");
        assert_eq!(json["pairingExpiresAt"], 1_700_000_000_000u64);
        assert!(json.get("api_token").is_none(), "no snake_case duplicate");

        let script = shell_init_script(&settings("tok", "CODE-1"));
        assert!(!script.contains("\"tok\""), "the IPC shape may carry it, the script may not");
        assert!(script.contains("\"CODE-1\""));
    }

    #[test]
    fn control_characters_are_escaped_not_passed_through() {
        let script = shell_init_script(&settings("", "a\u{1}b\nc"));
        assert!(script.contains("\\u0001"));
        assert!(script.contains("\\n"));
        assert!(!script.contains('\n'), "the script stays one line");
    }

    #[test]
    fn the_bootstrap_script_carries_the_engine_address() {
        let script = bootstrap_script(&settings("tok", "CODE-1"), "http://127.0.0.1:5178");
        assert!(
            script.contains("window.__GETWORT_ENGINE__ = \"http://127.0.0.1:5178\";"),
            "{script}"
        );
        assert!(script.contains("window.__GETWORT_SHELL__"));
    }

    #[test]
    fn a_non_loopback_engine_address_is_not_handed_to_the_page() {
        for hostile in [
            "https://127.0.0.1:5178",
            "http://evil.example",
            "http://127.0.0.1:5178@evil.example",
            "file:///etc/passwd",
            "not a url",
        ] {
            let script = bootstrap_script(&settings("tok", ""), hostile);
            assert!(
                script.contains("window.__GETWORT_ENGINE__ = \"\";"),
                "{hostile} must not become the engine: {script}"
            );
        }
    }

    #[test]
    fn the_shell_window_may_load_the_bundle_and_nothing_else() {
        let engine = "http://127.0.0.1:5178";
        // The app itself: the two spellings Tauri uses on Linux/macOS and Windows.
        assert!(shell_navigation_allowed("tauri://localhost/index.html", engine));
        assert!(shell_navigation_allowed("http://tauri.localhost/index.html", engine));
        assert!(shell_navigation_allowed("about:blank", engine));
        // The engine's own UI, which is still served for browsers and the CLI.
        assert!(shell_navigation_allowed("http://127.0.0.1:5178/", engine));
        // And nothing else, including the near-misses.
        assert!(!shell_navigation_allowed("https://evil.example/", engine));
        assert!(!shell_navigation_allowed("http://evil.example/tauri://localhost", engine));
        assert!(!shell_navigation_allowed("tauri://evil.example/x", engine));
        assert!(!shell_navigation_allowed("http://127.0.0.1:5179/", engine));
    }

    #[test]
    fn the_window_may_load_only_the_engine() {
        let base = "http://127.0.0.1:5178";
        assert!(navigation_allowed("http://127.0.0.1:5178/", base));
        assert!(navigation_allowed("http://127.0.0.1:5178/#/settings", base));
        assert!(navigation_allowed("http://127.0.0.1:5178/api/state", base));
        // The same engine, spelled the other way.
        assert!(navigation_allowed("http://localhost:5178/", base));
        assert!(navigation_allowed("about:blank", base));
        assert!(navigation_allowed("tauri://localhost/index.html", base));
    }

    #[test]
    fn every_other_page_is_refused() {
        let base = "http://127.0.0.1:5178";
        assert!(!navigation_allowed("https://evil.example/", base));
        assert!(!navigation_allowed("http://evil.example/", base));
        // Another port is another server, even on loopback.
        assert!(!navigation_allowed("http://127.0.0.1:5179/", base));
        // Scheme downgrade/upgrade to the same port is still a different origin.
        assert!(!navigation_allowed("https://127.0.0.1:5178/", base));
        // The classic: userinfo that *reads* as loopback.
        assert!(!navigation_allowed("http://127.0.0.1:5178@evil.example/", base));
        assert!(!navigation_allowed("http://evil.example/127.0.0.1:5178", base));
        assert!(!navigation_allowed("http://evil.example/?u=127.0.0.1:5178", base));
        assert!(!navigation_allowed("file:///etc/passwd", base));
        assert!(!navigation_allowed("javascript:alert(1)", base));
        assert!(!navigation_allowed("data:text/html,<script>alert(1)</script>", base));
        // A shell that cannot parse its own address opens nothing.
        assert!(!navigation_allowed("http://127.0.0.1:5178/", "not a url"));
    }

    #[test]
    fn the_origin_parser_handles_ipv6_and_default_ports() {
        assert_eq!(
            origin_of("http://[::1]:5178/x"),
            Some(("http".to_string(), "::1".to_string(), 5178))
        );
        assert_eq!(
            origin_of("http://127.0.0.1/x"),
            Some(("http".to_string(), "127.0.0.1".to_string(), 80))
        );
        assert_eq!(
            origin_of("HTTPS://LOCALHOST:443/x"),
            Some(("https".to_string(), "localhost".to_string(), 443))
        );
        assert_eq!(origin_of("nonsense"), None);
        assert_eq!(origin_of("http:///nohost"), None);
    }

    // ------------------------------------------------- the page's requests, end to end
    //
    // A real axum server on a real loopback port, and the same call the Tauri
    // command makes. What this proves: the token the shell holds is the one that
    // arrives, a wrong one is refused by the *engine* (401, not an exception the
    // page cannot show), and the three refusals happen before a socket is opened.

    /// A stub engine that answers 200 only to `authorization == expected`.
    async fn stub_engine(expected: &'static str) -> (String, tokio::task::JoinHandle<()>) {
        use axum::routing::get;
        use axum::Router;

        let app = Router::new().route(
            "/api/state",
            get(move |headers: axum::http::HeaderMap| async move {
                let seen = headers
                    .get(axum::http::header::AUTHORIZATION)
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                if seen == expected {
                    (
                        axum::http::StatusCode::OK,
                        format!("{{\"ok\":true,\"seen\":\"{seen}\"}}"),
                    )
                } else {
                    (axum::http::StatusCode::UNAUTHORIZED, String::from("{}"))
                }
            }),
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("could not bind a loopback port for the stub engine");
        let address = listener.local_addr().expect("no local address");
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{address}"), server)
    }

    #[tokio::test]
    async fn the_shell_sends_the_token_the_page_never_held() {
        let (base, server) = stub_engine("Bearer shell-owned").await;
        let reply = proxied_request(&base, "shell-owned", "GET", "/api/state", None)
            .await
            .expect("the stub engine is up");
        assert_eq!(reply.status, 200, "{}", reply.body);
        assert!(
            reply.body.contains("Bearer shell-owned"),
            "the engine did not see the shell's token: {}",
            reply.body
        );
        server.abort();
    }

    #[tokio::test]
    async fn a_stale_token_is_refused_by_the_engine_not_by_the_shell() {
        let (base, server) = stub_engine("Bearer shell-owned").await;
        let reply = proxied_request(&base, "stale", "GET", "/api/state", None)
            .await
            .expect("a 401 is an answer, not an error");
        assert_eq!(reply.status, 401);
        server.abort();
    }

    #[tokio::test]
    async fn no_token_means_no_authorization_header() {
        let (base, server) = stub_engine("").await;
        let reply = proxied_request(&base, "", "GET", "/api/state", None)
            .await
            .expect("the stub engine is up");
        assert_eq!(reply.status, 200, "{}", reply.body);
        server.abort();
    }

    #[tokio::test]
    async fn the_path_has_to_be_a_path() {
        for bad in [
            "http://evil.example/api/state",
            "//evil.example/api/state",
            "/api/../etc/passwd",
            "api/state",
            "/api/state\r\nHost: evil.example",
            "/api/state att",
            "",
        ] {
            let refused = proxied_request("http://127.0.0.1:9", "", "GET", bad, None).await;
            let error = refused.expect_err(&format!("{bad:?} was forwarded"));
            assert!(
                error.contains("path"),
                "{bad:?} was refused for the wrong reason: {error}"
            );
        }
    }

    #[tokio::test]
    async fn only_the_four_methods_the_interface_uses() {
        for good in ["GET", "post", "Patch", "DELETE"] {
            let sent = proxied_request("http://127.0.0.1:9", "", good, "/api/state", None).await;
            let error = sent.expect_err("nothing is listening on port 9");
            assert!(
                !error.contains("may not send"),
                "{good} was refused as a method: {error}"
            );
        }
        for bad in ["OPTIONS", "TRACE", "CONNECT", "", "get /api/state"] {
            let refused = proxied_request("http://127.0.0.1:9", "", bad, "/api/state", None).await;
            let error = refused.expect_err("a refused method cannot be sent");
            assert!(
                error.contains("may not send"),
                "{bad:?} was not refused as a method: {error}"
            );
        }
    }

    #[tokio::test]
    async fn the_origin_has_to_be_the_engines_own_loopback() {
        for bad in [
            "https://127.0.0.1:5178",
            "http://10.0.0.5:5178",
            "http://evil.example",
            "not a url",
            "",
        ] {
            let refused = proxied_request(bad, "", "GET", "/api/state", None).await;
            let error = refused.expect_err(&format!("{bad:?} was proxied to"));
            assert!(
                error.contains("loopback"),
                "{bad:?} was refused for the wrong reason: {error}"
            );
        }
    }

    #[test]
    fn the_shells_script_tells_the_page_which_transport_to_use() {
        // The flag and the command ship together: `web/src/api.ts` uses IPC only
        // when this is true, so a shell without `api_request` keeps the old path.
        let script = bootstrap_script(&settings("token", "code"), "http://127.0.0.1:5178");
        assert!(script.contains("window.__GETWORT_IPC__ = true"));
        assert!(script.contains("window.__GETWORT_ENGINE__ = \"http://127.0.0.1:5178\""));
    }

    // ------------------------------------------------------ the events, end to end

    /// Two frames and a comment over a real socket: the shell must see two payloads
    /// and must not invent one from the keep-alive.
    #[tokio::test]
    async fn the_shell_is_handed_the_same_frames_a_browser_would_see() {
        use axum::body::{Body, Bytes};
        use axum::http::Response;
        use axum::routing::get;
        use axum::Router;
        use futures_util::stream;

        let app = Router::new().route(
            "/api/events",
            get(|| async {
                let frames = stream::iter(vec![
                    Ok::<Bytes, std::io::Error>(Bytes::from(": connected\n\n")),
                    Ok(Bytes::from("data: {\"type\":\"hello\"}\n\n")),
                    Ok(Bytes::from("data: {\"type\":\"toast\"}\ndata: \"level\":\"info\"}\n\n")),
                ]);
                Response::builder()
                    .header("content-type", "text/event-stream")
                    .body(Body::from_stream(frames))
                    .expect("a valid response")
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = seen.clone();
        relay_events(&format!("http://{address}"), "", |payload| {
            if let Ok(mut guard) = sink.lock() {
                guard.push(payload.to_string());
            }
        })
        .await
        .expect("the stream closed cleanly");

        let payloads = seen.lock().unwrap().clone();
        assert_eq!(payloads.len(), 2, "saw {payloads:?}");
        assert_eq!(payloads[0], "{\"type\":\"hello\"}");
        // Multi-line data is joined with a newline, as the SSE format says.
        assert!(payloads[1].contains("\n"));
        server.abort();
    }

    #[tokio::test]
    async fn a_stream_that_answers_unauthorized_is_an_error_not_an_empty_live_view() {
        use axum::http::StatusCode;
        use axum::routing::get;
        use axum::Router;

        let app = Router::new().route("/api/events", get(|| async { StatusCode::UNAUTHORIZED }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let error = relay_events(&format!("http://{address}"), "stale", |_| {})
            .await
            .expect_err("a 401 is not a stream");
        assert!(error.contains("401"), "{error}");
        server.abort();
    }

    fn download_frame(needs_target: bool, id: &str) -> String {
        serde_json::json!({
            "type": "download",
            "reason": if needs_target { "target" } else { "probe" },
            "download": {
                "id": id,
                "url": "http://127.0.0.1:1/file.bin",
                "fileName": "file.bin",
                "needsTarget": needs_target,
                "status": "paused",
                "createdAt": 1_700_000_000_000u64,
                "size": 0u64,
                "downloaded": 0u64,
            }
        })
        .to_string()
    }

    #[test]
    fn a_capture_waiting_for_a_folder_is_the_only_frame_that_raises_the_window() {
        // The exact shape capture_download produces: Paused, needsTarget, id.
        assert_eq!(capture_waiting_id(&download_frame(true, "abc-1")).as_deref(), Some("abc-1"));
        // The probe's re-announce does not ask again.
        assert_eq!(capture_waiting_id(&download_frame(false, "abc-1")), None);
        // Neither does any other event type, nor garbage on the wire.
        assert_eq!(capture_waiting_id(r#"{"type":"settings","settings":{}}"#), None);
        assert_eq!(capture_waiting_id(r#"{"type":"download"}"#), None);
        assert_eq!(capture_waiting_id("not json at all"), None);
        assert_eq!(capture_waiting_id(""), None);
        // An empty id is not a target the shell can show once per.
        assert_eq!(capture_waiting_id(&download_frame(true, "")), None);
    }

    #[test]
    fn a_capture_that_got_an_answer_is_the_only_frame_that_clears_the_signal() {
        assert_eq!(capture_resolved_id(&download_frame(false, "abc-1")).as_deref(), Some("abc-1"));
        assert_eq!(capture_resolved_id(&download_frame(true, "abc-1")), None);
        // Deleting the row ("Cancel" in the dialog) answers it too.
        assert_eq!(capture_resolved_id(r#"{"type":"removed","id":"abc-1"}"#).as_deref(), Some("abc-1"));
        assert_eq!(capture_resolved_id(r#"{"type":"removed"}"#), None);
        assert_eq!(capture_resolved_id(r#"{"type":"approvals"}"#), None);
        assert_eq!(capture_resolved_id("not json"), None);
    }

    #[test]
    fn a_keep_alive_is_not_an_event() {
        assert_eq!(sse_payload(": connected\n\n"), None);
        assert_eq!(sse_payload("data: {}\n\n"), Some("{}".to_string()));
        assert_eq!(sse_payload("data: a\ndata: b\n"), Some("a\nb".to_string()));
        // No leading space is legal too, and both spellings must survive.
        assert_eq!(sse_payload("data:{}"), Some("{}".to_string()));
        assert_eq!(sse_payload("event: hello\n\n"), None);
    }
}
