//! Native messaging host: the browser talks to the engine over a pipe.
//!
//! Port scanning works, but it is a guess: the app may have moved, a firewall
//! may refuse the loopback connection, or the page may be sandboxed in a way that
//! makes CORS awkward. Chrome and Firefox both offer the same answer — the
//! browser launches a program and speaks to it over stdin/stdout with a tiny
//! framing protocol (`4-byte little-endian length, then JSON`).
//!
//! This module is the whole host:
//!
//! * [`read_frame`] / [`write_frame`] — the framing, tested against hand-built
//!   bytes (a short frame, a truncated header, a clean EOF);
//! * [`run_stdio`] — the loop the browser starts (`getwort-server
//!   --native-messaging`), which finds the engine on loopback and proxies
//!   requests to it, so the extension does not need a port at all;
//! * [`install`] — writes the manifest the browser needs (per browser, per OS)
//!   and on Windows also the registry key that points at it.
//!
//! Everything here fails with a sentence rather than a silent no-op: the user
//! typed a command and should see what happened.

use anyhow::{anyhow, bail};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The name both the manifest and `chrome.runtime.connectNative` must use.
pub const HOST_NAME: &str = "com.getwort.host";

/// Firefox matches on the extension's gecko id, not on an origin.
pub const GECKO_ID: &str = "getwort@local";

/// Ports scanned when the host has to find its own engine.
const PORT_FIRST: u16 = 5178;
const PORT_COUNT: u16 = 20;

/// Chrome caps a native message at 1 MiB from the browser, 1 MiB to it.
pub const MAX_FRAME: usize = 1024 * 1024;

/// Read one length-prefixed JSON message. `Ok(None)` is a clean EOF.
pub fn read_frame(reader: &mut impl Read) -> anyhow::Result<Option<Vec<u8>>> {
    let mut header = [0u8; 4];
    match reader.read_exact(&mut header) {
        Ok(()) => {}
        // The browser closes the pipe when the extension goes away, which is a
        // normal way for this process to end.
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error.into()),
    }
    let length = u32::from_le_bytes(header) as usize;
    if length == 0 {
        return Ok(Some(Vec::new()));
    }
    if length > MAX_FRAME {
        bail!("native message of {length} bytes is over the 1 MiB limit");
    }
    let mut payload = vec![0u8; length];
    reader.read_exact(&mut payload)?;
    Ok(Some(payload))
}

/// Write one length-prefixed JSON message and flush it.
pub fn write_frame(writer: &mut impl Write, payload: &[u8]) -> anyhow::Result<()> {
    if payload.len() > MAX_FRAME {
        bail!("native reply of {} bytes is over the 1 MiB limit", payload.len());
    }
    let mut frame = Vec::with_capacity(payload.len() + 4);
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(payload);
    writer.write_all(&frame)?;
    writer.flush()?;
    Ok(())
}

/// Where the desktop app lives: an explicit override for portable layouts and
/// tests, otherwise the executable next to this host.
fn app_path() -> Option<PathBuf> {
    if let Ok(over) = std::env::var("GETWORT_APP_PATH") {
        let path = PathBuf::from(over);
        if path.is_file() {
            return Some(path);
        }
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.to_path_buf();
    let name = if cfg!(windows) { "getwort.exe" } else { "getwort" };
    let candidate = dir.join(name);
    if candidate.is_file() {
        Some(candidate)
    } else {
        None
    }
}

/// Start the desktop app, detached. The app is meant to outlive this host, so
/// the handle is only used to reap the child, never to wait on it.
fn launch_app() -> Option<std::process::Child> {
    let path = app_path()?;
    std::process::Command::new(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()
}

/// Find the engine, starting the app first when nothing is listening.
///
/// A browser click is a request to download, so it is also the moment to start
/// the program that downloads: Prism's host does the same (`prism
/// --background`, then wait up to 5 s). Without this step a capture with the
/// app closed can only fail, and the file stays in the browser.
pub async fn find_or_start(client: &reqwest::Client) -> Option<(u16, Value)> {
    if let Some(found) = find_engine(client).await {
        return Some(found);
    }
    let mut child = launch_app()?;
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if let Some(found) = find_engine(client).await {
            let _ = child.try_wait();
            return Some(found);
        }
    }
    let _ = child.try_wait();
    None
}

/// Find a GetWort engine on loopback: the port it published first, then the
/// whole window, and every answer must introduce itself.
pub async fn find_engine(client: &reqwest::Client) -> Option<(u16, Value)> {
    // One file first: the engine's port moves, its data directory does not.
    // A stale file is not a failure — the port is proved before it is trusted,
    // and the scan below still runs.
    if let Some(port) = published_port() {
        if let Some(body) = probe_port(client, port).await {
            return Some((port, body));
        }
    }
    for offset in 0..PORT_COUNT {
        let port = PORT_FIRST + offset;
        if let Some(body) = probe_port(client, port).await {
            return Some((port, body));
        }
    }
    None
}

/// The port the engine published in `ipc.json`, if it published one.
fn published_port() -> Option<u16> {
    read_published_port(&crate::config::data_dir().join("ipc.json"))
}

/// Read the port out of an `ipc.json` at a known path.
///
/// Any junk is `None`, never a panic: a truncated file, a string where a number
/// belongs, a port outside `u16`. A stale file must not take the host down —
/// the scan behind it is still there.
fn read_published_port(path: &std::path::Path) -> Option<u16> {
    let text = std::fs::read_to_string(path).ok()?;
    let body: Value = serde_json::from_str(&text).ok()?;
    body.get("port")
        .and_then(Value::as_u64)
        .and_then(|port| u16::try_from(port).ok())
}

/// Ask one port whether GetWort lives there. The answer has to introduce
/// itself: another program on this port is not an engine.
async fn probe_port(client: &reqwest::Client, port: u16) -> Option<Value> {
    let url = format!("http://127.0.0.1:{port}/api/health");
    let response = client
        .get(url)
        .timeout(Duration::from_millis(400))
        .send()
        .await
        .ok()?;
    let status = response.status();
    // `reqwest` is built without its `json` feature on purpose: one fewer
    // dependency edge for a single call site.
    let text = response.text().await.ok()?;
    let body = serde_json::from_str::<Value>(&text).ok()?;
    let ours = body.get("app").and_then(|value| value.as_str()) == Some("getwort")
        || body.get("name").and_then(|value| value.as_str()) == Some("GetWort");
    if status.is_success() && ours {
        Some(body)
    } else {
        None
    }
}

/// Answer one request from the browser.
pub async fn handle(client: &reqwest::Client, request: Value) -> Value {
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let command = request
        .get("cmd")
        .and_then(|value| value.as_str())
        .unwrap_or("request");

    match command {
        "ping" => match find_or_start(client).await {
            Some((port, health)) => json!({
                "id": id,
                "ok": true,
                "port": port,
                "app": "getwort",
                "version": health.get("version").cloned().unwrap_or(Value::Null),
                "tokenRequired": health.get("tokenRequired").cloned().unwrap_or(json!(false)),
            }),
            None => json!({
                "id": id,
                "ok": false,
                "error": "GetWort is not listening on 127.0.0.1:5178-5197, and starting it did not help — open the app by hand",
            }),
        },
        "request" => {
            let Some(port) = find_or_start(client).await.map(|(port, _)| port) else {
                return json!({
                    "id": id,
                    "ok": false,
                    "error": "GetWort is not listening on 127.0.0.1:5178-5197, and starting it did not help — open the app by hand",
                });
            };
            let method = request
                .get("method")
                .and_then(|value| value.as_str())
                .unwrap_or("GET")
                .to_ascii_uppercase();
            let path = request
                .get("path")
                .and_then(|value| value.as_str())
                .unwrap_or("/api/health");
            // Only our own API: the host must not become a general proxy.
            if !path.starts_with("/api/") {
                return json!({"id": id, "ok": false, "error": "only /api paths are proxied"});
            }
            let url = format!("http://127.0.0.1:{port}{path}");
            let mut builder = match method.as_str() {
                "GET" => client.get(url),
                "POST" => client.post(url),
                "PATCH" => client.patch(url),
                "DELETE" => client.delete(url),
                other => return json!({"id": id, "ok": false, "error": format!("{other} is not proxied")}),
            };
            if let Some(token) = request.get("token").and_then(|value| value.as_str()) {
                if !token.trim().is_empty() {
                    builder = builder.header("Authorization", format!("Bearer {}", token.trim()));
                }
            }
            if let Some(body) = request.get("body") {
                builder = builder.header("Content-Type", "application/json").body(body.to_string());
            }
            match builder.timeout(Duration::from_secs(30)).send().await {
                Ok(response) => {
                    let status = response.status().as_u16();
                    let text = response.text().await.unwrap_or_default();
                    let body: Value = serde_json::from_str(&text).unwrap_or(Value::String(text));
                    json!({"id": id, "ok": response_ok(status), "status": status, "body": body, "port": port})
                }
                Err(error) => json!({"id": id, "ok": false, "error": format!("{error}")}),
            }
        }
        other => json!({"id": id, "ok": false, "error": format!("unknown command {other}")}),
    }
}

fn response_ok(status: u16) -> bool {
    (200..300).contains(&status)
}

/// The stdio loop a browser starts. Reads until the pipe closes.
pub fn run_stdio() -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let client = reqwest::Client::builder()
        .user_agent(format!("GetWort-native/{}", env!("CARGO_PKG_VERSION")))
        .build()?;

    let stdin = std::io::stdin();
    let mut reader = std::io::BufReader::new(stdin.lock());
    let stdout = std::io::stdout();
    let mut writer = stdout.lock();

    while let Some(frame) = read_frame(&mut reader)? {
        let request: Value = match serde_json::from_slice(&frame) {
            Ok(value) => value,
            Err(error) => json!({"cmd": "request", "id": Value::Null, "bad": error.to_string()}),
        };
        let reply = match request.get("bad").and_then(|value| value.as_str()) {
            Some(message) => json!({"ok": false, "error": format!("bad JSON: {message}")}),
            None => runtime.block_on(handle(&client, request)),
        };
        let payload = serde_json::to_vec(&reply)?;
        write_frame(&mut writer, &payload)?;
    }
    Ok(())
}

/// One manifest to write: where it goes and what it says.
struct Manifest {
    path: PathBuf,
    content: String,
}

fn exe_path() -> anyhow::Result<PathBuf> {
    Ok(std::env::current_exe()?)
}

fn chrome_manifest(binary: &Path, extension_id: &str) -> String {
    json!({
        "name": HOST_NAME,
        "description": "GetWort engine bridge",
        "path": binary.to_string_lossy(),
        "type": "stdio",
        "allowed_origins": [format!("chrome-extension://{extension_id}/")],
    })
    .to_string()
}

fn firefox_manifest(binary: &Path) -> String {
    json!({
        "name": HOST_NAME,
        "description": "GetWort engine bridge",
        "path": binary.to_string_lossy(),
        "type": "stdio",
        "allowed_extensions": [GECKO_ID],
    })
    .to_string()
}

/// Directories Chrome-likes look in, per platform, plus Firefox's own.
fn manifest_targets(binary: &Path, extension_id: &str) -> Vec<Manifest> {
    let chrome = chrome_manifest(binary, extension_id);
    let firefox = firefox_manifest(binary);
    let mut out = Vec::new();

    #[cfg(target_os = "linux")]
    {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        for browser in [
            ".config/google-chrome",
            ".config/chromium",
            ".config/microsoft-edge",
            ".config/BraveSoftware/Brave-Browser",
        ] {
            out.push(Manifest {
                path: home
                    .join(browser)
                    .join("NativeMessagingHosts")
                    .join(format!("{HOST_NAME}.json")),
                content: chrome.clone(),
            });
        }
        out.push(Manifest {
            path: home
                .join(".mozilla/native-messaging-hosts")
                .join(format!("{HOST_NAME}.json")),
            content: firefox,
        });
    }

    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        for browser in [
            "Library/Application Support/Google/Chrome",
            "Library/Application Support/Chromium",
            "Library/Application Support/Microsoft Edge",
            "Library/Application Support/BraveSoftware/Brave-Browser",
        ] {
            out.push(Manifest {
                path: home
                    .join(browser)
                    .join("NativeMessagingHosts")
                    .join(format!("{HOST_NAME}.json")),
                content: chrome.clone(),
            });
        }
        out.push(Manifest {
            path: home
                .join("Library/Application Support/Mozilla/NativeMessagingHosts")
                .join(format!("{HOST_NAME}.json")),
            content: firefox,
        });
    }

    #[cfg(target_os = "windows")]
    {
        // Windows finds hosts through the registry, which points at a file
        // anywhere on disk: the data directory is as good as any.
        let dir = crate::config::data_dir();
        out.push(Manifest {
            path: dir.join(format!("{HOST_NAME}.json")),
            content: chrome.clone(),
        });
        out.push(Manifest {
            path: dir.join(format!("{HOST_NAME}.firefox.json")),
            content: firefox,
        });
    }

    out
}

/// What `install` did, so the UI can say it out loud.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallReport {
    pub host: String,
    pub binary: String,
    pub written: Vec<String>,
    pub failed: Vec<String>,
    /// Chrome needs the extension's ID, which only the browser's own page knows.
    pub extension_id: String,
}

/// Write the manifests for the extension id the user pasted.
pub fn install(extension_id: &str) -> anyhow::Result<InstallReport> {
    let extension_id = extension_id.trim();
    if extension_id.is_empty() {
        bail!("Paste the extension ID from chrome://extensions first");
    }
    if !extension_id
        .chars()
        .all(|character| character.is_ascii_lowercase() || character.is_ascii_digit())
        || extension_id.len() < 16
    {
        bail!("That does not look like an extension ID (32 lowercase letters a-p)");
    }

    let binary = exe_path()?;
    let mut written = Vec::new();
    let mut failed = Vec::new();

    for manifest in manifest_targets(&binary, extension_id) {
        let path = manifest.path.clone();
        let result = (|| -> anyhow::Result<()> {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&path, manifest.content.as_bytes())?;
            Ok(())
        })();
        match result {
            Ok(()) => written.push(path.to_string_lossy().to_string()),
            Err(error) => failed.push(format!("{}: {error}", path.to_string_lossy())),
        }
    }

    #[cfg(target_os = "windows")]
    {
        // HKCU\Software\<Browser>\NativeMessagingHosts\<name> = path to the JSON.
        let manifest = crate::config::data_dir().join(format!("{HOST_NAME}.json"));
        for key in [
            "Software\\Google\\Chrome\\NativeMessagingHosts",
            "Software\\Chromium\\NativeMessagingHosts",
            "Software\\Microsoft\\Edge\\NativeMessagingHosts",
        ] {
            let status = std::process::Command::new("reg")
                .args([
                    "add",
                    &format!("{key}\\{HOST_NAME}"),
                    "/ve",
                    "/t",
                    "REG_SZ",
                    "/d",
                    &manifest.to_string_lossy(),
                    "/f",
                ])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
            match status {
                Ok(status) if status.success() => {}
                _ => failed.push(format!("registry {key} (is this a normal user session?)")),
            }
        }
    }

    if written.is_empty() {
        return Err(anyhow!(
            "No browser manifest could be written: {}",
            failed.join("; ")
        ));
    }

    Ok(InstallReport {
        host: HOST_NAME.to_string(),
        binary: binary.to_string_lossy().to_string(),
        written,
        failed,
        extension_id: extension_id.to_string(),
    })
}

/// Every place a manifest would live, plus whether it is there right now.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostStatus {
    pub host: String,
    pub binary: String,
    pub firefox_id: String,
    pub manifests: Vec<PathBuf>,
    pub installed: Vec<String>,
}

pub fn status() -> HostStatus {
    let binary = exe_path().unwrap_or_default();
    // The extension id does not matter for the paths, only the directories.
    let manifests: Vec<PathBuf> = manifest_targets(&binary, "unknown")
        .into_iter()
        .map(|manifest| manifest.path)
        .collect();
    let installed = manifests
        .iter()
        .filter(|path| path.exists())
        .map(|path| path.to_string_lossy().to_string())
        .collect();
    HostStatus {
        host: HOST_NAME.to_string(),
        binary: binary.to_string_lossy().to_string(),
        firefox_id: GECKO_ID.to_string(),
        manifests,
        installed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn frames_round_trip() {
        let payload = br#"{"cmd":"ping"}"#;
        let mut buffer = Vec::new();
        write_frame(&mut buffer, payload).unwrap();
        assert_eq!(&buffer[..4], &(payload.len() as u32).to_le_bytes());
        assert_eq!(buffer.len(), payload.len() + 4);

        let mut reader = Cursor::new(buffer);
        let frame = read_frame(&mut reader).unwrap().unwrap();
        assert_eq!(frame, payload.to_vec());
        assert!(read_frame(&mut reader).unwrap().is_none(), "clean EOF");
    }

    #[test]
    fn a_truncated_header_is_an_eof_not_an_error() {
        let mut reader = Cursor::new(vec![0x02, 0x00]);
        assert!(read_frame(&mut reader).unwrap().is_none());
    }

    #[test]
    fn oversized_frames_are_refused_both_ways() {
        let mut reader = Cursor::new(((MAX_FRAME as u32) + 1).to_le_bytes().to_vec());
        let error = read_frame(&mut reader).unwrap_err().to_string();
        assert!(error.contains("1 MiB"), "got: {error}");

        let mut sink = Vec::new();
        let big = vec![b'x'; MAX_FRAME + 1];
        assert!(write_frame(&mut sink, &big).is_err());
    }

    #[test]
    fn a_zero_length_frame_is_an_empty_message() {
        let mut reader = Cursor::new(0u32.to_le_bytes().to_vec());
        assert_eq!(read_frame(&mut reader).unwrap(), Some(Vec::new()));
    }

    #[test]
    fn manifests_point_at_this_binary_and_the_extension() {
        let binary = Path::new("/opt/getwort");
        let chrome: Value = serde_json::from_str(&chrome_manifest(binary, "abcdefghijklmnop")).unwrap();
        assert_eq!(chrome["name"], HOST_NAME);
        assert_eq!(chrome["type"], "stdio");
        assert_eq!(chrome["path"], "/opt/getwort");
        assert_eq!(chrome["allowed_origins"][0], "chrome-extension://abcdefghijklmnop/");

        let firefox: Value = serde_json::from_str(&firefox_manifest(binary)).unwrap();
        assert_eq!(firefox["allowed_extensions"][0], GECKO_ID);
        assert!(firefox.get("allowed_origins").is_none());
    }

    #[test]
    fn install_needs_a_plausible_extension_id() {
        assert!(install("").is_err());
        assert!(install("SHORT").is_err());
        // A real id is 32 letters in a-p; this one is not.
        assert!(install("www.example.com-is-not-an-id").is_err());
    }

    #[test]
    fn status_always_has_a_host_name() {
        let status = status();
        assert_eq!(status.host, HOST_NAME);
        assert_eq!(status.firefox_id, GECKO_ID);
    }
}

#[cfg(test)]
mod published_port_tests {
    use super::read_published_port;
    use std::io::Write;

    fn write(name: &str, body: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "getwort-ipc-{name}-{}-{}.json",
            std::process::id(),
            crate::util::now_ms()
        ));
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(body.as_bytes()).unwrap();
        path
    }

    #[test]
    fn reads_the_published_port() {
        let path = write("ok", r#"{"app":"getwort","port":5183,"pid":7}"#);
        assert_eq!(read_published_port(&path), Some(5183));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn junk_is_none_not_a_panic() {
        let truncated = write("truncated", r#"{"app":"getwort","por"#);
        assert_eq!(read_published_port(&truncated), None);
        let _ = std::fs::remove_file(truncated);

        let text_port = write("text", r#"{"port":"5183"}"#);
        assert_eq!(read_published_port(&text_port), None);
        let _ = std::fs::remove_file(text_port);

        let too_big = write("big", r#"{"port":99999}"#);
        assert_eq!(read_published_port(&too_big), None);
        let _ = std::fs::remove_file(too_big);

        let missing = write("none", r#"{"app":"getwort"}"#);
        assert_eq!(read_published_port(&missing), None);
        let _ = std::fs::remove_file(missing);

        assert_eq!(
            read_published_port(std::path::Path::new("/nonexistent/getwort/ipc.json")),
            None
        );
    }
}
