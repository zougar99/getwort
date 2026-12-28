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
///
/// Two ids exist in the wild because this build has shipped both: the domain
/// form below (what the extension is today, and what a permanent install already
/// has in its storage) and the older short form. A native host may list several
/// in `allowed_extensions`, so it lists both — an id change must never be the
/// reason a working install stops talking to the app.
pub const GECKO_ID: &str = "getwort@zougar99.github.io";

/// Every gecko id this host answers to, newest first.
pub const GECKO_IDS: [&str; 2] = ["getwort@zougar99.github.io", "getwort@local"];

/// The Chromium id this repository's extension always has, because `build.sh`
/// puts the public half of a key pair in its manifest. A stable id is what makes
/// "install the host" a once-only step: an unpacked reload keeps the same origin,
/// so `allowed_origins` does not go stale every time the folder is loaded again.
pub const CHROME_ID: &str = "elejdlbdkkmokmoppaegakokkejkkgbb";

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
    let mut candidates: Vec<PathBuf> = Vec::new();

    // Next to the host first: that is where a portable build keeps the pair.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for name in [
                "GetWort.exe",
                "getwort.exe",
                "GetWort",
                "getwort",
                // macOS bundle layout
                "../Resources/GetWort",
            ] {
                candidates.push(dir.join(name));
            }
        }
    }

    // Then the places the installers actually put it. Deliberately a list, not
    // `PATH`: a host that runs whatever `PATH` resolves to is a way to run an
    // arbitrary program from a web page (B-01).
    #[cfg(target_os = "linux")]
    {
        for path in [
            "/usr/bin/getwort",
            "/usr/local/bin/getwort",
            "/opt/getwort/getwort",
            "/opt/GetWort/getwort",
        ] {
            candidates.push(PathBuf::from(path));
        }
        if let Some(home) = std::env::var_os("HOME") {
            candidates.push(PathBuf::from(home).join(".local/bin/getwort"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        candidates.push(PathBuf::from("/Applications/GetWort.app/Contents/MacOS/GetWort"));
        if let Some(home) = std::env::var_os("HOME") {
            candidates.push(
                PathBuf::from(home).join("Applications/GetWort.app/Contents/MacOS/GetWort"),
            );
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let base = PathBuf::from(local);
            candidates.push(base.join("Programs/GetWort/GetWort.exe"));
            candidates.push(base.join("GetWort/GetWort.exe"));
        }
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            candidates.push(PathBuf::from(pf).join("GetWort/GetWort.exe"));
        }
    }

    candidates.into_iter().find(|path| path.is_file())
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
    let launched = app_path();
    note(&format!(
        "no engine answered; app_path={:?} published_port={:?}",
        launched,
        published_port()
    ));
    let mut child = launch_app()?;
    note("launched the app, waiting up to 5 s");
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
        note(&format!("published port {port} did not answer as GetWort"));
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
            // The caller's token wins when it has one (a paired browser from an
            // older build), otherwise the host supplies the engine's own token
            // from the `0600` file. That is the point of the host: an extension
            // needs neither the port nor a pairing code, because the browser has
            // already decided *which* extension is talking to us — the manifest's
            // allowed origins — before a byte reaches this process.
            let supplied = request
                .get("token")
                .and_then(|value| value.as_str())
                .map(str::trim)
                .filter(|token| !token.is_empty())
                .map(str::to_string);
            let token = supplied.or_else(|| crate::store::read_token(&crate::config::data_dir()));
            if let Some(token) = token {
                builder = builder.header("Authorization", format!("Bearer {token}"));
            }
            if let Some(body) = request_body(&request) {
                builder = builder.header("Content-Type", "application/json").body(body);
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

/// The body to forward, from either shape a caller has.
///
/// `Value::to_string()` on a **string** value produces `"{\"url\":…}"` — quoted,
/// which the engine's JSON extractor refuses with a 400 that says nothing about why.
/// An extension that has already serialised its body sends exactly that, so both
/// shapes are accepted: a string is forwarded as it is (it is the caller's JSON), and
/// an object is serialised. `null` and absence mean no body at all.
///
/// This was found by the browser workflow test, which posted a serialised string and
/// got `400 Bad Request` and `"[object Object]"` back.
fn request_body(request: &Value) -> Option<String> {
    match request.get("body")? {
        Value::Null => None,
        Value::String(text) if text.trim().is_empty() => None,
        Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

fn response_ok(status: u16) -> bool {
    (200..300).contains(&status)
}

/// The stdio loop a browser starts. Reads until the pipe closes.
/// A line in `native-host.log`, best effort.
///
/// The browser owns this process's stderr: Chromium swallows it unless it is
/// started with logging, so "the extension does nothing" arrives with no reason
/// attached. A short log next to the engine's own files is what makes that
/// answerable from the outside — including from CI, which is where it was needed.
fn note(line: &str) {
    let path = crate::config::data_dir().join("native-host.log");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or(0);
    let row = format!("{stamp} {line}\n");
    if let Ok(meta) = std::fs::metadata(&path) {
        // A log that grows forever in a user's profile is a bug of its own.
        if meta.len() > 64 * 1024 {
            let _ = std::fs::remove_file(&path);
        }
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    use std::io::Write as _;
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = file.write_all(row.as_bytes());
    }
}

pub fn run_stdio() -> anyhow::Result<()> {
    note(&format!(
        "start argv={:?} data_dir={}",
        std::env::args().skip(1).collect::<Vec<String>>(),
        crate::config::data_dir().display()
    ));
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
        note(&format!("frame {} bytes", frame.len()));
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
        note(&format!("reply {} bytes", payload.len()));
    }
    note("stdin closed");
    Ok(())
}

/// One manifest to write: where it goes and what it says.
struct Manifest {
    path: PathBuf,
    content: String,
}

/// One manifest that both browser families accept: Chromium reads
/// `allowed_origins`, Firefox reads `allowed_extensions`, and each ignores the
/// other's key. Used where a single file has to serve both (Windows registry).
#[cfg(any(target_os = "windows", test))]
fn merged_manifest(binary: &Path, chrome_id: &str, gecko_id: &str) -> String {
    let mut value: Value = serde_json::from_str(&firefox_manifest(binary, &firefox_ids(gecko_id)))
        .unwrap_or_else(|_| json!({}));
    if let Some(object) = value.as_object_mut() {
        object.insert(
            "allowed_origins".to_string(),
            json!([format!("chrome-extension://{chrome_id}/")]),
        );
    }
    value.to_string()
}

/// The ids written into `allowed_extensions`: the one asked for, plus every id
/// this build has ever shipped, so an older install is not locked out.
fn firefox_ids(asked: &str) -> Vec<String> {
    let mut ids: Vec<String> = vec![asked.to_string()];
    for known in GECKO_IDS {
        if !ids.iter().any(|id| id == known) {
            ids.push(known.to_string());
        }
    }
    ids
}

/// A Chrome extension id: 16-32 characters, a-p or a digit.
pub(crate) fn looks_like_chrome_id(id: &str) -> bool {
    id.len() >= 16
        && id
            .chars()
            .all(|character| matches!(character, 'a'..='p' | '0'..='9'))
}

/// A Firefox add-on id, which is what `allowed_extensions` is matched against:
/// `name@domain`, no spaces, no slashes.
pub(crate) fn looks_like_gecko_id(id: &str) -> bool {
    let mut parts = id.split('@');
    let name = parts.next().unwrap_or_default();
    let domain = parts.next().unwrap_or_default();
    !name.is_empty()
        && !domain.is_empty()
        && parts.next().is_none()
        && !id.contains(' ')
        && !id.contains('/')
}

/// Where the browser should start the host from.
///
/// The host is its own executable (`getwort-host`), so "the binary the browser
/// runs" is no longer "whatever is running right now": the desktop app and the
/// CLI both write manifests that point at a program they did not compile into.
/// The order is deliberate and short — an override, then this binary when it *is*
/// the host, then next to it, then the places the installers put it. Never `PATH`:
/// a host that runs whatever `PATH` resolves to is a way to run an arbitrary
/// program from a web page.
pub fn host_binary() -> Option<PathBuf> {
    if let Ok(over) = std::env::var("GETWORT_HOST_BIN") {
        let path = PathBuf::from(over.trim());
        if path.is_file() {
            return Some(path);
        }
    }

    let current = std::env::current_exe().ok();
    if let Some(exe) = current.as_deref() {
        let stem = exe.file_stem().and_then(|value| value.to_str()).unwrap_or_default();
        if stem.eq_ignore_ascii_case("getwort-host") {
            return Some(exe.to_path_buf());
        }
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = current.as_deref().and_then(|exe| exe.parent()) {
        for name in ["getwort-host", "getwort-host.exe"] {
            candidates.push(dir.join(name));
        }
    }

    #[cfg(target_os = "windows")]
    {
        for root in [
            std::env::var("LOCALAPPDATA").ok().map(PathBuf::from),
            std::env::var("ProgramFiles").ok().map(PathBuf::from),
            std::env::var("ProgramFiles(x86)").ok().map(PathBuf::from),
        ]
        .into_iter()
        .flatten()
        {
            candidates.push(root.join("GetWort").join("getwort-host.exe"));
        }
    }

    #[cfg(target_os = "linux")]
    {
        for path in [
            "/usr/lib/getwort/getwort-host",
            "/usr/lib/GetWort/getwort-host",
            "/usr/bin/getwort-host",
            "/usr/local/bin/getwort-host",
            "/opt/getwort/getwort-host",
            "/opt/GetWort/getwort-host",
        ] {
            candidates.push(PathBuf::from(path));
        }
    }

    #[cfg(target_os = "macos")]
    {
        candidates.push(PathBuf::from("/Applications/GetWort.app/Contents/MacOS/getwort-host"));
    }

    candidates.into_iter().find(|path| path.is_file())
}

/// What `--uninstall-native-host` removed.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct UninstallReport {
    pub removed: Vec<String>,
    pub failed: Vec<String>,
}

/// Remove every manifest this build would have written, and the Windows keys.
///
/// The counterpart of [`install`], because an uninstaller that leaves a manifest
/// pointing at a deleted binary turns "the app is gone" into "the extension does
/// nothing, silently".
pub fn uninstall() -> anyhow::Result<UninstallReport> {
    let binary = host_binary().unwrap_or_else(|| PathBuf::from("getwort-host"));
    // The `mut` is only exercised on Windows (the registry cleanup); on other
    // platforms the binding is never mutated.
    #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
    let mut report = remove_manifests(manifest_targets(&binary, None, GECKO_ID));

    #[cfg(target_os = "windows")]
    {
        for key in [
            "Software\\Google\\Chrome\\NativeMessagingHosts",
            "Software\\Chromium\\NativeMessagingHosts",
            "Software\\Microsoft\\Edge\\NativeMessagingHosts",
            "Software\\Mozilla\\NativeMessagingHosts",
        ] {
            let status = std::process::Command::new("reg")
                .args(["delete", &format!("HKCU\\{key}\\{HOST_NAME}"), "/f", "/reg:64"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
            match status {
                Ok(status) if status.success() => report.removed.push(format!("registry {key}")),
                // A key that was never there is not a failure to report.
                _ => {}
            }
        }
    }

    Ok(report)
}

/// Delete a set of manifests, keeping a record of what went and what refused.
fn remove_manifests(manifests: Vec<Manifest>) -> UninstallReport {
    let mut report = UninstallReport::default();
    for manifest in manifests {
        let path = manifest.path;
        if !path.exists() {
            continue;
        }
        match std::fs::remove_file(&path) {
            Ok(()) => report.removed.push(path.to_string_lossy().to_string()),
            Err(error) => report
                .failed
                .push(format!("{}: {error}", path.to_string_lossy())),
        }
    }
    report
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

fn firefox_manifest(binary: &Path, gecko_ids: &[String]) -> String {
    json!({
        "name": HOST_NAME,
        "description": "GetWort engine bridge",
        "path": binary.to_string_lossy(),
        "type": "stdio",
        "allowed_extensions": gecko_ids,
    })
    .to_string()
}

/// Directories Chrome-likes look in, per platform, plus Firefox's own.
fn manifest_targets(binary: &Path, chrome_id: Option<&str>, gecko_id: &str) -> Vec<Manifest> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    manifest_targets_in(&home, binary, chrome_id, gecko_id)
}

/// The same list, with the platform's home directory supplied. Split out so
/// the startup repair can be tested without touching the real one.
fn manifest_targets_in(home: &Path, binary: &Path, chrome_id: Option<&str>, gecko_id: &str) -> Vec<Manifest> {
    let chrome = chrome_manifest(binary, chrome_id.unwrap_or(GECKO_ID));
    let firefox = firefox_manifest(binary, &firefox_ids(gecko_id));
    let mut out = Vec::new();

    #[cfg(target_os = "windows")]
    let _ = home;

    #[cfg(target_os = "linux")]
    {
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
        // Windows finds hosts through the registry, which points at one file
        // anywhere on disk — and every browser's key can point at the *same*
        // file. So there is one, carrying both shapes: `allowed_origins` for the
        // Chromium browsers and `allowed_extensions` for Firefox, each ignoring
        // the key that is not theirs.
        //
        // Two files with one registry key used to mean Firefox read the Chromium
        // manifest, which has no `allowed_extensions` at all — a refusal with no
        // error, again.
        out.push(Manifest {
            path: crate::config::data_dir().join(format!("{HOST_NAME}.json")),
            content: merged_manifest(binary, chrome_id.unwrap_or(GECKO_ID), gecko_id),
        });
        let _ = (chrome, firefox);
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
    /// The id written into `allowed_extensions`, which Firefox matches against.
    pub firefox_id: String,
}

/// Write the manifests for the extension id the user pasted.
pub fn install(extension_id: &str) -> anyhow::Result<InstallReport> {
    let given = extension_id.trim();
    // No argument means "the ids this repository builds": the gecko id is fixed
    // in `build.sh`, and the Chromium id is fixed by the public key it embeds.
    let given = if given.is_empty() { CHROME_ID } else { given };
    // Firefox never sees a Chrome extension id: it matches the gecko id in the
    // add-on's own manifest. Refusing anything without the a-p shape is what
    // made the Firefox half of this impossible to install from the app.
    let looks_chrome = looks_like_chrome_id(given);
    let looks_gecko = looks_like_gecko_id(given);
    if !looks_chrome && !looks_gecko {
        bail!(
            "That does not look like an add-on id: Chrome uses 32 letters a-p, Firefox uses name@example"
        );
    }
    let gecko_id = if looks_gecko { given } else { GECKO_ID };

    let binary = host_binary().ok_or_else(|| {
        anyhow::anyhow!(
            "the native host binary (getwort-host) was not found next to {} or in the system locations — install GetWort, or set GETWORT_HOST_BIN",
            exe_path()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|_| "this program".to_string())
        )
    })?;
    let mut written = Vec::new();
    let mut failed = Vec::new();

    let chrome_id = if looks_chrome { Some(given) } else { None };
    for manifest in manifest_targets(&binary, chrome_id, gecko_id) {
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
        // The Mozilla key is the only way Firefox on Windows finds a host: the
        // JSON file alone is inert there. It was missing, so every Windows
        // Firefox user had an extension that could never reach the app.
        for key in [
            "Software\\Google\\Chrome\\NativeMessagingHosts",
            "Software\\Chromium\\NativeMessagingHosts",
            "Software\\Microsoft\\Edge\\NativeMessagingHosts",
            "Software\\Mozilla\\NativeMessagingHosts",
        ] {
            let status = std::process::Command::new("reg")
                .args([
                    "add",
                    // The hive is not optional: `reg add Software\...` is an
                    // invalid key name, and the failure is silent unless the
                    // status is checked. That is how every Windows machine got
                    // an extension that could never reach the app, with the
                    // doctor cheerfully reporting the manifests were written.
                    &format!("HKCU\\{key}\\{HOST_NAME}"),
                    "/ve",
                    "/t",
                    "REG_SZ",
                    "/d",
                    &manifest.to_string_lossy(),
                    "/f",
                    // A 32-bit shell would otherwise write the Wow6432Node view,
                    // where a 64-bit Firefox never looks.
                    "/reg:64",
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
        extension_id: given.to_string(),
        firefox_id: gecko_id.to_string(),
    })
}

/// Make the browser integration correct, from the app, without a terminal.
///
/// Two things go stale on their own and both look exactly like "the extension
/// does nothing":
///
/// * the **path** in the manifest, after an update installs the binary
///   somewhere else;
/// * the **list of ids**, when the extension's gecko id changes between builds.
///
/// So this rewrites every manifest this machine already has, always with every
/// id this build answers to, and on Windows also fixes the registry keys — but
/// it never **creates** a registration: registering a host is the user's
/// decision (A6), made through the Approvals dock or the host CLI.
///
/// Best effort by design: it runs at startup and must never stop the app from
/// starting. What it rewrote is returned so the UI can show it.
pub fn ensure() -> Vec<String> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    // No host binary means no correct path to write: say so, write nothing.
    let Some(binary) = host_binary() else {
        log::info!("native host: nothing repaired — getwort-host binary not found");
        return Vec::new();
    };
    ensure_in(&home, &binary)
}

/// Repair only, and only what is already there.
///
/// This runs at every startup (`lib.rs`) and behind the *Repair* button, so it
/// must never be a way to register a host without the user deciding: an
/// approval-less write path here would walk straight through A6. It rewrites a
/// manifest **that already exists** (its path, id list or both go stale after
/// an update) and it never creates one — registering is a user decision made
/// through the Approvals dock (A6) or `getwort-host --install-native-host`.
fn ensure_in(home: &Path, binary: &Path) -> Vec<String> {
    let mut done = Vec::new();
    let mut had_existing = false;
    for manifest in manifest_targets_in(home, binary, Some(CHROME_ID), GECKO_ID) {
        let Ok(current) = std::fs::read_to_string(&manifest.path) else {
            // Not installed on this machine — say nothing, write nothing (A6).
            continue;
        };
        had_existing = true;
        if current == manifest.content {
            continue;
        }
        if std::fs::write(&manifest.path, manifest.content.as_bytes()).is_ok() {
            done.push(format!("repaired {}", manifest.path.to_string_lossy()));
        }
    }
    #[cfg(target_os = "windows")]
    {
        if !had_existing {
            // The registry is the other half of registration; it is only
            // refreshed together with an installation that already exists.
            return done;
        }
        let manifest = crate::config::data_dir().join(format!("{HOST_NAME}.json"));
        for key in [
            "Software\\Google\\Chrome\\NativeMessagingHosts",
            "Software\\Chromium\\NativeMessagingHosts",
            "Software\\Microsoft\\Edge\\NativeMessagingHosts",
            "Software\\Mozilla\\NativeMessagingHosts",
        ] {
            let status = std::process::Command::new("reg")
                .args([
                    "add",
                    &format!("HKCU\\{key}\\{HOST_NAME}"),
                    "/ve",
                    "/t",
                    "REG_SZ",
                    "/d",
                    &manifest.to_string_lossy(),
                    "/f",
                    "/reg:64",
                ])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
            if matches!(status, Ok(status) if status.success()) {
                done.push(format!("registry {key}"));
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = had_existing;
    done
}

/// Every place a manifest would live, plus whether it is there right now.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostStatus {
    pub host: String,
    /// Where the browser would start the host from; `None` means nobody can.
    pub binary: Option<PathBuf>,
    pub firefox_id: String,
    pub manifests: Vec<PathBuf>,
    pub installed: Vec<String>,
    /// The desktop app this host would start, when it can find one.
    pub app: Option<String>,
    /// The first port in the scan window that accepted a connection.
    pub listening: Option<u16>,
    /// Everything that would stop a browser from reaching this binary, in the
    /// order it would fail. Empty means the manifests are there and agree.
    pub problems: Vec<String>,
}

pub fn status() -> HostStatus {
    let binary = host_binary();
    // The extension id does not matter for the paths, only the directories.
    let manifests: Vec<PathBuf> = manifest_targets(
        binary.as_deref().unwrap_or_else(|| Path::new("getwort-host")),
        None,
        GECKO_ID,
    )
        .into_iter()
        .map(|manifest| manifest.path)
        .collect();
    let installed: Vec<String> = manifests
        .iter()
        .filter(|path| path.exists())
        .map(|path| path.to_string_lossy().to_string())
        .collect();

    // A manifest that exists can still be useless: it may point at a binary
    // that was moved by an update, or allow an extension id that is not this
    // add-on's. Both look exactly like "the extension does nothing".
    let mut problems: Vec<String> = Vec::new();
    for path in &manifests {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(_) => {
                problems.push(format!("not written: {}", path.to_string_lossy()));
                continue;
            }
        };
        let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        match value.get("path").and_then(Value::as_str) {
            Some(target) if !Path::new(target).exists() => problems.push(format!(
                "{}: points at {target}, which is not there",
                path.to_string_lossy()
            )),
            Some(_) => {}
            None => problems.push(format!(
                "{}: has no \"path\" entry",
                path.to_string_lossy()
            )),
        }
        if let Some(list) = value.get("allowed_extensions").and_then(Value::as_array) {
            let allowed: Vec<&str> = list.iter().filter_map(Value::as_str).collect();
            if !allowed.iter().any(|id| GECKO_IDS.contains(id)) {
                problems.push(format!(
                    "{}: allows {:?}, but this build of the add-on is {GECKO_ID}",
                    path.to_string_lossy(),
                    allowed
                ));
            }
        }
    }

    let app = app_path();
    let listening = (0..PORT_COUNT)
        .map(|offset| PORT_FIRST + offset)
        .find(|port| {
            let address = std::net::SocketAddr::from(([127, 0, 0, 1], *port));
            std::net::TcpStream::connect_timeout(&address, Duration::from_millis(120)).is_ok()
        });
    if app.is_none() {
        problems.push(
            "no GetWort app next to this host or in a known install location: a capture with the app closed cannot start it".to_string(),
        );
    }
    if listening.is_none() {
        problems.push(format!(
            "nothing is listening on {PORT_FIRST}-{}: the app is not running",
            PORT_FIRST + PORT_COUNT - 1
        ));
    }

    HostStatus {
        host: HOST_NAME.to_string(),
        binary: binary.clone(),
        firefox_id: GECKO_ID.to_string(),
        manifests,
        installed,
        app: app.map(|path| path.to_string_lossy().to_string()),
        listening,
        problems,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn a_serialised_body_is_forwarded_as_it_is_and_an_object_is_serialised() {
        // The bug this pins: `Value::to_string()` on a string quotes it, and the
        // engine answered 400 with nothing to say about why. The extension's own
        // transport parses its body into an object first; a caller that does not
        // must still work.
        let serialised = json!({"cmd": "request", "body": "{\"url\":\"https://example.com/a.bin\"}"});
        assert_eq!(
            request_body(&serialised).as_deref(),
            Some("{\"url\":\"https://example.com/a.bin\"}"),
            "a string body is already JSON"
        );

        let object = json!({"cmd": "request", "body": {"url": "https://example.com/a.bin"}});
        let forwarded = request_body(&object).expect("an object becomes a body");
        assert!(!forwarded.starts_with('"'), "no quotes around a serialised object");
        assert_eq!(
            serde_json::from_str::<Value>(&forwarded).unwrap(),
            json!({"url": "https://example.com/a.bin"})
        );

        assert_eq!(request_body(&json!({"cmd": "request"})), None, "absent");
        assert_eq!(request_body(&json!({"cmd": "request", "body": null})), None, "null");
        assert_eq!(request_body(&json!({"cmd": "request", "body": "  "})), None, "blank");
    }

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

        let firefox: Value =
            serde_json::from_str(&firefox_manifest(binary, &firefox_ids(GECKO_ID))).unwrap();
        assert_eq!(firefox["allowed_extensions"][0], GECKO_ID);
        assert!(firefox.get("allowed_origins").is_none());
    }

    #[test]
    fn a_firefox_id_is_a_thing_that_can_be_installed() {
        // Firefox matches the gecko id, not a Chrome id, so refusing it is what
        // made the extension unreachable from the app.
        assert!(looks_like_gecko_id(GECKO_ID));
        assert!(looks_like_gecko_id("getwort@zougar99.github.io"));
        assert!(!looks_like_gecko_id("getwort"));
        assert!(!looks_like_gecko_id("@nothing"));
        assert!(!looks_like_gecko_id("two@at@signs"));
        assert!(!looks_like_gecko_id("has space@here"));
        assert!(!looks_like_gecko_id(""));
    }

    #[test]
    fn a_manifest_answers_to_every_id_this_build_has_shipped() {
        let ids = firefox_ids(GECKO_ID);
        // The one asked for, and the older short form: an install from before
        // the rename keeps working instead of going silent.
        assert!(ids.contains(&GECKO_ID.to_string()));
        assert!(ids.contains(&"getwort@local".to_string()));
        // No duplicates when the asked-for id is already in the list.
        let mut sorted = ids.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len());
        let asked_old = firefox_ids("getwort@local");
        assert_eq!(asked_old.len(), 2);
        // A stranger's id is honoured too, and ours ride along.
        let stranger = firefox_ids("someone@else.example");
        assert!(stranger.contains(&"someone@else.example".to_string()));
        assert!(stranger.contains(&GECKO_ID.to_string()));
    }

    #[test]
    fn the_merged_manifest_speaks_both_languages() {
        // Windows has one file and one registry key per browser, all pointing at
        // it, so it must carry both keys. Chromium ignores `allowed_extensions`,
        // Firefox ignores `allowed_origins` — but a file with only one of them
        // makes the other browser refuse without saying why.
        let manifest = merged_manifest(Path::new("/opt/getwort-server"), CHROME_ID, GECKO_ID);
        let value: Value = serde_json::from_str(&manifest).unwrap();
        assert_eq!(value["name"], json!(HOST_NAME));
        assert_eq!(value["type"], json!("stdio"));
        assert_eq!(
            value["allowed_origins"][0],
            json!(format!("chrome-extension://{CHROME_ID}/"))
        );
        let ids = value["allowed_extensions"].as_array().expect("allowed_extensions");
        assert!(ids.iter().any(|id| id == GECKO_ID));
        assert!(ids.iter().any(|id| id == "getwort@local"));
    }

    #[test]
    fn the_firefox_manifest_lists_them_all() {
        let manifest = firefox_manifest(Path::new("/opt/getwort-server"), &firefox_ids(GECKO_ID));
        let value: Value = serde_json::from_str(&manifest).unwrap();
        let list = value["allowed_extensions"].as_array().expect("allowed_extensions");
        assert_eq!(list.len(), 2);
        assert!(list.iter().any(|id| id == GECKO_ID));
    }

    #[test]
    fn a_chrome_id_is_still_a_chrome_id() {
        assert!(looks_like_chrome_id("abcdefghijklmnop"));
        assert!(looks_like_chrome_id("abcdefghijklmnopabcdefghijklmnop"));
        assert!(!looks_like_chrome_id("getwort@local"));
        assert!(!looks_like_chrome_id("SHORT"));
    }

    #[test]
    fn install_needs_a_plausible_extension_id() {
        // No argument now means the ids this repository builds, so the check is
        // that those two constants are well formed — and that junk is still
        // refused *before* anything is written.
        assert!(looks_like_chrome_id(CHROME_ID));
        assert!(looks_like_gecko_id(GECKO_ID));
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

#[cfg(test)]
mod host_binary_tests {
    use super::*;

    #[test]
    fn the_host_binary_is_not_whatever_path_says() {
        // The override is the only way to point a manifest somewhere else, and it
        // has to be a real file: a directory or a typo must not become the program
        // a browser launches.
        let dir = std::env::temp_dir().join(format!("getwort-host-bin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let real = dir.join("getwort-host");
        std::fs::write(&real, b"not really a program").unwrap();

        let previous = std::env::var_os("GETWORT_HOST_BIN");
        std::env::set_var("GETWORT_HOST_BIN", &real);
        assert_eq!(host_binary().as_deref(), Some(real.as_path()));

        std::env::set_var("GETWORT_HOST_BIN", &dir);
        assert_ne!(host_binary().as_deref(), Some(dir.as_path()));

        std::env::set_var("GETWORT_HOST_BIN", dir.join("typo"));
        assert_ne!(host_binary().as_deref(), Some(dir.join("typo").as_path()));

        match previous {
            Some(value) => std::env::set_var("GETWORT_HOST_BIN", value),
            None => std::env::remove_var("GETWORT_HOST_BIN"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn uninstalling_forgets_what_is_there_and_ignores_what_is_not() {
        // A manifest left behind points at a binary the user deleted: the browser
        // opens the pipe, nothing answers, and the extension has no way to say why.
        let dir = std::env::temp_dir().join(format!("getwort-uninstall-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let present = dir.join("com.getwort.host.json");
        std::fs::write(&present, b"{}").unwrap();
        let missing = dir.join("never-written.json");

        let report = remove_manifests(vec![
            Manifest {
                path: present.clone(),
                content: String::new(),
            },
            Manifest {
                path: missing,
                content: String::new(),
            },
        ]);

        assert!(!present.exists());
        assert_eq!(report.removed, vec![present.to_string_lossy().to_string()]);
        assert!(report.failed.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_os = "windows"))]
    fn scratch_home(tag: &str) -> PathBuf {
        let home = std::env::temp_dir().join(format!(
            "getwort-ensure-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&home).unwrap();
        home
    }

    // A6: a startup hook or the repair button must never be a way to
    // register a browser host the user did not ask for.
    #[cfg(not(target_os = "windows"))]
    #[test]
    fn ensure_never_creates_a_manifest_where_none_existed() {
        let home = scratch_home("create");
        let fake_host = home.join("getwort-host");
        std::fs::write(&fake_host, b"host").unwrap();

        let done = ensure_in(&home, &fake_host);
        assert!(done.is_empty(), "repair must report nothing on a fresh machine");
        for manifest in manifest_targets_in(&home, &fake_host, Some(CHROME_ID), GECKO_ID) {
            assert!(!manifest.path.exists(), "repair must not create {}", manifest.path.display());
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn ensure_repairs_only_the_existing_manifest_and_points_at_this_builds_host() {
        let home = scratch_home("repair");
        let fake_host = home.join("elsewhere").join("getwort-host");
        std::fs::create_dir_all(fake_host.parent().unwrap()).unwrap();
        std::fs::write(&fake_host, b"host").unwrap();

        let targets = manifest_targets_in(&home, &fake_host, Some(CHROME_ID), GECKO_ID);
        let chrome = targets
            .iter()
            .find(|manifest| manifest.content.contains("allowed_origins"))
            .expect("a chromium-shaped manifest target exists on this platform")
            .path
            .clone();
        std::fs::create_dir_all(chrome.parent().unwrap()).unwrap();
        std::fs::write(
            &chrome,
            r#"{"name":"com.getwort.host","path":"/old/getwort-host","type":"stdio","allowed_origins":["chrome-extension://old/"]}"#,
        )
        .unwrap();

        let done = ensure_in(&home, &fake_host);
        assert_eq!(done.len(), 1, "exactly the stale manifest is repaired: {done:?}");
        let repaired = std::fs::read_to_string(&chrome).unwrap();
        assert!(repaired.contains(&fake_host.to_string_lossy().to_string()));
        assert!(repaired.contains(CHROME_ID));
        // The firefox-shaped target was never created.
        for manifest in manifest_targets_in(&home, &fake_host, Some(CHROME_ID), GECKO_ID) {
            if manifest.content.contains("allowed_extensions") {
                assert!(!manifest.path.exists());
            }
        }

        // Second run is a no-op: repair does not churn an already-correct file.
        assert!(ensure_in(&home, &fake_host).is_empty());
        let _ = std::fs::remove_dir_all(&home);
    }
}
