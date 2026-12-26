//! The desktop shell's bridge to its own window — and the one thing it refuses.
//!
//! The engine stopped publishing the API token and the pairing code over HTTP
//! (audit S3/C4): any page on the machine could read them off `/api/state`. The
//! desktop shell therefore hands its own webview the two values **in-process**,
//! through an initialisation script that never touches the network — the
//! transitional shape until the shell exposes them over Tauri IPC instead.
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
/// A frozen object with the two credentials and the pairing deadline. Frozen so a
/// page (or an injected snippet on a page that should not be there) cannot
/// reassign it and have a later reader trust the replacement.
pub fn shell_init_script(settings: &Settings) -> String {
    let credentials = ShellCredentials::from_settings(settings);
    format!(
        "window.__GETWORT_SHELL__ = Object.freeze({{ apiToken: {}, pairingCode: {}, pairingExpiresAt: {}, shell: true }});",
        js_string(&credentials.api_token),
        js_string(&credentials.pairing_code),
        credentials.pairing_expires_at
    )
}

/// The full script the shell injects: the engine's address, then the credentials.
///
/// Both assignments happen before the page's first script, so the UI knows where
/// the API is and what to authenticate with on its very first request — the app
/// used to discover one by guessing a port and the other by asking the user
/// (audit S7).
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
    format!(
        "window.__GETWORT_ENGINE__ = {};\n{}",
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
    fn a_token_that_tries_to_break_out_stays_inside_its_literal() {
        // The payload's text is allowed to appear — inside the string it is inert.
        // What must not happen is a quote that ends the literal and turns the rest
        // into code, so the assertion is on the *structure*: four delimiters
        // (`apiToken` and `pairingCode`), never six.
        let hostile = "\"; window.pwned = 1; //";
        let script = shell_init_script(&settings(hostile, "ABCD-1234"));
        assert_eq!(
            unescaped_quotes(&script),
            4,
            "the token may not close its own literal: {script}"
        );
        assert!(script.contains("\\\""), "the quote is escaped: {script}");
        assert_eq!(
            script.matches("apiToken: ").count(),
            1,
            "one assignment, not two"
        );
        // The escaped form is what a parser sees, so the object still has 5 keys.
        for key in ["apiToken", "pairingCode", "pairingExpiresAt", "shell"] {
            assert!(script.contains(key), "{key} survives");
        }
    }

    #[test]
    fn a_closing_script_tag_cannot_end_the_block() {
        let script = shell_init_script(&settings("</script><script>alert(1)</script>", ""));
        assert!(!script.contains("</script>"), "no raw end tag: {script}");
        assert!(!script.contains("<script>"), "no raw open tag either");
    }

    #[test]
    fn the_script_carries_the_values_and_nothing_url_shaped() {
        let script = shell_init_script(&settings("deadbeef", "WXYZ-9876"));
        assert!(script.contains("apiToken: \"deadbeef\""));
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
    fn the_ipc_shape_and_the_script_shape_agree() {
        let credentials = ShellCredentials::from_settings(&settings("tok", "CODE-1"));
        let json = serde_json::to_value(&credentials).expect("serde");
        assert!(json["apiToken"].is_string(), "camelCase, as desktop.ts reads it");
        assert_eq!(json["pairingCode"], "CODE-1");
        assert_eq!(json["pairingExpiresAt"], 1_700_000_000_000u64);
        assert!(json.get("api_token").is_none(), "no snake_case duplicate");

        let script = shell_init_script(&settings("tok", "CODE-1"));
        assert!(script.contains("\"tok\""));
        assert!(script.contains("\"CODE-1\""));
    }

    #[test]
    fn control_characters_are_escaped_not_passed_through() {
        let script = shell_init_script(&settings("a\u{1}b\nc", ""));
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
}
