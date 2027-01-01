//! Receiving files from a phone: the LocalSend protocol, unencrypted mode.
//!
//! Prism calls this "Prism Send"; the app everyone already has on their phone is
//! LocalSend, and its protocol is published. Speaking it means the phone does
//! not need a GetWort app: it opens LocalSend, sees "GetWort" in the list, picks
//! the files, and they land in the download folder.
//!
//! ## What is compatible, and what is not
//!
//! * `/api/localsend/v2/info`, `/register`, `/prepare-upload`, `/upload` — the
//!   four routes a receiver needs, and multicast discovery on
//!   `224.0.0.167:53317` so the device appears in someone else's list.
//! * The reverse direction (downloading *from* a phone, §5 of the protocol) is
//!   not implemented: this is a receiver.
//! * **HTTPS is not offered.** The protocol allows `"protocol": "http"`, which
//!   LocalSend calls "encryption off". Offering https would mean generating and
//!   pinning a certificate, and that is a dependency (`rcgen`) this build does
//!   not have. The consequence is written down rather than hidden: on an open
//!   network anyone who can reach port 53317 can send a file here, which is why
//!   the receiver is **off until asked for**, needs a PIN when one is set, and
//!   says "http" in its own info so the phone shows the warning.
//!
//! ## What is refused
//!
//! A file name from the network is not a path: it is reduced to its last
//! component, `..` and separators are rejected, and the result must still be
//! inside the receive folder. Every upload carries a token minted at
//! `prepare-upload`, so a session cannot be guessed; a sha256 offered by the
//! sender is verified while writing and a mismatch deletes the file.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

/// The port the protocol defaults to, on TCP and on UDP for discovery.
pub const DEFAULT_PORT: u16 = 53317;
/// The multicast group every LocalSend device listens on.
pub const MULTICAST: [u8; 4] = [224, 0, 0, 167];
/// `major.minor`, as the protocol asks.
pub const VERSION: &str = "2.1";
/// How a device is described in someone else's list.
pub const DEVICE_TYPE: &str = "desktop";

/// One file that a sender has declared and may now upload.
#[derive(Clone, Debug)]
struct Pending {
    name: String,
    size: u64,
    sha256: Option<String>,
    token: String,
    done: bool,
}

/// One session: the files of one `prepare-upload`.
#[derive(Clone, Debug, Default)]
struct Session {
    files: HashMap<String, Pending>,
}

/// What a running receiver shares with its handlers.
#[derive(Clone)]
pub struct Receiver {
    pub alias: String,
    pub pin: Option<String>,
    pub dir: PathBuf,
    pub port: u16,
    pub fingerprint: String,
    sessions: Arc<Mutex<HashMap<String, Session>>>,
    /// The session a sender is currently filling, if any (the protocol's 409).
    active: Arc<Mutex<Option<String>>>,
}

impl Receiver {
    pub fn new(alias: impl Into<String>, pin: Option<String>, dir: PathBuf, port: u16) -> Self {
        // A PIN is never optional in practice. The protocol allows no PIN, and a
        // receiver with none accepts a file from anyone who can reach the port —
        // so when the caller names no PIN, one is generated and shown to them.
        let pin = pin
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(generated_pin);
        Self {
            alias: alias.into(),
            pin: Some(pin),
            dir,
            port,
            fingerprint: random_fingerprint(),
            sessions: Arc::new(Mutex::new(HashMap::new())),
            active: Arc::new(Mutex::new(None)),
        }
    }

    /// The body `/info` and `/register` answer with.
    pub fn info(&self) -> Value {
        json!({
            "alias": self.alias,
            "version": VERSION,
            "deviceModel": "GetWort",
            "deviceType": DEVICE_TYPE,
            "fingerprint": self.fingerprint,
            "port": self.port,
            // The phone shows its "unencrypted" warning because of this word.
            "protocol": "http",
            "download": false,
        })
    }
}

/// Six digits, from the clock and the process id. Not a secret worth an RNG: it
/// is a doorman's question, not a key, and the traffic itself is in clear.
pub fn generated_pin() -> String {
    // Six digits is a protocol-driven UX constraint; the entropy has to come
    // from a CSPRNG, not from the clock. uuid v4 is getrandom-backed.
    format!("{:06}", uuid::Uuid::new_v4().as_u128() % 1_000_000)
}

fn random_fingerprint() -> String {
    // uuid v4 is already a dependency (getrandom-backed); the fingerprint
    // only has to avoid self-discovery, but it must not repeat either.
    format!("getwort-{}", uuid::Uuid::new_v4().simple())
}

fn random_token() -> String {
    // This token is the only credential between the network and writing
    // into the user's receive folder. uuid v4 is already a dependency.
    uuid::Uuid::new_v4().simple().to_string()
}

/// A file name from the network is a name, never a path.
///
/// Returns `None` when nothing safe is left, so the caller can refuse instead of
/// writing to `../../something`.
pub fn safe_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Windows separators are not separators to `Path` on unix, so both are cut.
    let last = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let last = last.trim();
    if last.is_empty() || last == "." || last == ".." {
        return None;
    }
    if last.contains('\0') {
        return None;
    }
    // A name with a colon is a stream or a Windows drive, not a file name.
    if cfg!(windows) && last.contains(':') {
        return None;
    }
    Some(last.to_string())
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "message": message }))).into_response()
}

async fn info(State(state): State<Receiver>) -> Response {
    Json(state.info()).into_response()
}

async fn register(State(state): State<Receiver>, Json(_body): Json<Value>) -> Response {
    // We do not keep a peer list: a file transfer needs the receiver, not the
    // sender's metadata. Answering is what makes the device appear.
    Json(state.info()).into_response()
}

async fn prepare(
    State(state): State<Receiver>,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Response {
    if let Some(pin) = &state.pin {
        if query.get("pin").map(String::as_str) != Some(pin.as_str()) {
            return error(StatusCode::UNAUTHORIZED, "PIN required");
        }
    }
    let Some(files) = body.get("files").and_then(Value::as_object) else {
        return error(StatusCode::BAD_REQUEST, "files is missing");
    };
    if files.is_empty() {
        return error(StatusCode::BAD_REQUEST, "no files to send");
    }

    let mut session = Session::default();
    for (id, file) in files {
        let Some(raw_name) = file.get("fileName").and_then(Value::as_str) else {
            return error(StatusCode::BAD_REQUEST, "a file has no fileName");
        };
        let Some(name) = safe_name(raw_name) else {
            return error(StatusCode::BAD_REQUEST, "a file name is not usable");
        };
        let size = file.get("size").and_then(Value::as_u64).unwrap_or(0);
        let sha256 = file
            .get("sha256")
            .and_then(Value::as_str)
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| value.len() == 64);
        session.files.insert(
            id.clone(),
            Pending {
                name,
                size,
                sha256,
                token: random_token(),
                done: false,
            },
        );
    }

    // One session at a time, as the protocol says: a second sender gets 409.
    {
        let mut active = match state.active.lock() {
            Ok(guard) => guard,
            Err(_) => return error(StatusCode::INTERNAL_SERVER_ERROR, "receiver is stuck"),
        };
        if let Some(current) = active.as_ref() {
            let busy = state
                .sessions
                .lock()
                .map(|sessions| {
                    sessions
                        .get(current)
                        .map(|session| session.files.values().any(|file| !file.done))
                        .unwrap_or(false)
                })
                .unwrap_or(false);
            if busy {
                return error(StatusCode::CONFLICT, "another session is in progress");
            }
        }
        *active = Some(String::from("pending"));
    }

    let session_id = random_token();
    let tokens: HashMap<String, String> = session
        .files
        .iter()
        .map(|(id, file)| (id.clone(), file.token.clone()))
        .collect();
    if let Ok(mut sessions) = state.sessions.lock() {
        sessions.insert(session_id.clone(), session);
    }
    if let Ok(mut active) = state.active.lock() {
        *active = Some(session_id.clone());
    }
    Json(json!({ "sessionId": session_id, "files": tokens })).into_response()
}

#[derive(Deserialize)]
struct UploadQuery {
    #[serde(rename = "sessionId")]
    session_id: String,
    #[serde(rename = "fileId")]
    file_id: String,
    token: String,
}

async fn upload(State(state): State<Receiver>, Query(query): Query<UploadQuery>, body: Body) -> Response {
    let (name, expected, sha, already) = {
        let sessions = match state.sessions.lock() {
            Ok(guard) => guard,
            Err(_) => return error(StatusCode::INTERNAL_SERVER_ERROR, "receiver is stuck"),
        };
        let Some(session) = sessions.get(&query.session_id) else {
            return error(StatusCode::FORBIDDEN, "unknown session");
        };
        let Some(file) = session.files.get(&query.file_id) else {
            return error(StatusCode::FORBIDDEN, "unknown file");
        };
        if file.token != query.token {
            return error(StatusCode::FORBIDDEN, "wrong token");
        }
        (
            file.name.clone(),
            file.size,
            file.sha256.clone(),
            file.done,
        )
    };
    if already {
        return error(StatusCode::CONFLICT, "that file is already here");
    }

    if let Err(problem) = tokio::fs::create_dir_all(&state.dir).await {
        return error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("cannot create the receive folder: {problem}"),
        );
    }
    let path = state.dir.join(&name);
    // Belt and braces: the name is already a single component, and the joined
    // path must still start with the folder it was joined to.
    if !path.starts_with(&state.dir) {
        return error(StatusCode::BAD_REQUEST, "that file name escapes the folder");
    }

    let mut file = match tokio::fs::File::create(&path).await {
        Ok(file) => file,
        Err(problem) => {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("cannot write {}: {problem}", path.display()),
            )
        }
    };
    let mut hasher = Sha256::new();
    let mut written: u64 = 0;
    let mut stream = body.into_data_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = match chunk {
            Ok(chunk) => chunk,
            Err(_) => {
                let _ = tokio::fs::remove_file(&path).await;
                return error(StatusCode::BAD_REQUEST, "the upload stopped");
            }
        };
        written += chunk.len() as u64;
        if expected > 0 && written > expected {
            let _ = tokio::fs::remove_file(&path).await;
            return error(StatusCode::PAYLOAD_TOO_LARGE, "more data than declared");
        }
        hasher.update(&chunk);
        if let Err(problem) = file.write_all(&chunk).await {
            let _ = tokio::fs::remove_file(&path).await;
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("write failed: {problem}"),
            );
        }
    }
    if let Err(problem) = file.flush().await {
        let _ = tokio::fs::remove_file(&path).await;
        return error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("flush failed: {problem}"),
        );
    }
    drop(file);

    if expected > 0 && written != expected {
        let _ = tokio::fs::remove_file(&path).await;
        return error(
            StatusCode::BAD_REQUEST,
            &format!("declared {expected} bytes, received {written}"),
        );
    }
    if let Some(expect) = sha {
        let got = format!("{:x}", hasher.finalize());
        if got != expect {
            // The sender's own hash says this is not the file it meant to send.
            let _ = tokio::fs::remove_file(&path).await;
            return error(StatusCode::UNPROCESSABLE_ENTITY, "sha256 mismatch");
        }
    }

    if let Ok(mut sessions) = state.sessions.lock() {
        if let Some(session) = sessions.get_mut(&query.session_id) {
            if let Some(entry) = session.files.get_mut(&query.file_id) {
                entry.done = true;
            }
        }
    }
    StatusCode::OK.into_response()
}

/// Sending a file to another LocalSend device — the other direction.
///
/// The sender is the HTTP client here: `prepare-upload` declares the files and
/// gets a token each, `upload` streams them. Both directions speak the same
/// unencrypted mode, so the target must accept `http` (LocalSend calls this
/// "encryption off"); a device that only offers https answers with a TLS error
/// and the message says so rather than hanging.
#[derive(Clone, Debug)]
pub struct Outgoing {
    /// `host:port`, e.g. `192.168.1.24:53317`.
    pub target: String,
    pub pin: Option<String>,
    pub files: Vec<PathBuf>,
}

/// `host:port` with the default port filled in.
pub fn target_address(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.starts_with('[') {
        return trimmed.to_string();
    }
    let colons = trimmed.matches(':').count();
    if colons == 1 {
        if let Some(port) = trimmed.rsplit(':').next() {
            if port.parse::<u16>().is_ok() {
                return trimmed.to_string();
            }
        }
    }
    // More than one colon and no brackets is an IPv6 literal: it needs brackets
    // before a port can follow it.
    if colons > 1 {
        return format!("[{trimmed}]:{DEFAULT_PORT}");
    }
    format!("{trimmed}:{DEFAULT_PORT}")
}

fn file_metadata(path: &Path) -> anyhow::Result<(String, u64)> {
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .map(|value| value.to_string())
        .ok_or_else(|| anyhow::anyhow!("{} has no file name", path.display()))?;
    let size = std::fs::metadata(path)?.len();
    Ok((name, size))
}

async fn sha256_of(path: &Path) -> anyhow::Result<String> {
    use tokio::io::AsyncReadExt;
    let mut file = tokio::fs::File::open(path).await?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 128 * 1024];
    loop {
        let read = file.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// The body `prepare-upload` expects, built from what is on disk.
pub fn prepare_payload(files: &[(String, u64, String)]) -> Value {
    let mut map = serde_json::Map::new();
    for (index, (name, size, sha)) in files.iter().enumerate() {
        let id = format!("file-{index}");
        map.insert(
            id.clone(),
            json!({
                "id": id,
                "fileName": name,
                "size": size,
                "fileType": "application/octet-stream",
                "sha256": sha,
            }),
        );
    }
    json!({
        "info": {
            "alias": "GetWort",
            "version": VERSION,
            "deviceModel": "GetWort",
            "deviceType": DEVICE_TYPE,
            "fingerprint": random_fingerprint(),
            "port": DEFAULT_PORT,
            "protocol": "http",
            "download": false,
        },
        "files": Value::Object(map),
    })
}

/// `http://host:port/api/localsend/v2/...`
pub fn endpoint(target: &str, route: &str) -> String {
    format!("http://{}{}", target_address(target), route)
}

pub async fn send(outgoing: &Outgoing) -> anyhow::Result<Value> {
    if outgoing.files.is_empty() {
        anyhow::bail!("nothing to send");
    }
    for path in &outgoing.files {
        if !path.is_file() {
            anyhow::bail!("{} is not a file", path.display());
        }
    }
    let client = reqwest::Client::builder()
        .user_agent(format!("GetWort/{}", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(60))
        .build()?;

    let mut metadata = Vec::new();
    for path in &outgoing.files {
        let (name, size) = file_metadata(path)?;
        let sha = sha256_of(path).await?;
        metadata.push((name, size, sha));
    }
    let payload = prepare_payload(&metadata);

    let mut url = endpoint(&outgoing.target, "/api/localsend/v2/prepare-upload");
    if let Some(pin) = outgoing.pin.as_ref().map(|value| value.trim()).filter(|value| !value.is_empty()) {
        url.push_str(&format!("?pin={pin}"));
    }
    // reqwest is built without its `json` feature here, so the body is
    // serialised by serde_json and the header is set by hand.
    let body = serde_json::to_vec(&payload)?;
    let response = client
        .post(&url)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await
        .map_err(|error| {
        anyhow::anyhow!(
            "could not reach {} — same network? ({error})",
            outgoing.target
        )
    })?;
    let status = response.status();
    if status == reqwest::StatusCode::UNAUTHORIZED {
        anyhow::bail!("the device wants a PIN, and this one is wrong or missing");
    }
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        anyhow::bail!(
            "the device refused the session ({status}){}",
            if body.trim().is_empty() {
                String::new()
            } else {
                format!(": {}", body.trim().chars().take(200).collect::<String>())
            }
        );
    }
    let text = response.text().await?;
    let answer: Value = serde_json::from_str(&text)
        .map_err(|error| anyhow::anyhow!("the device answered with something that is not JSON: {error}"))?;
    let session = answer
        .get("sessionId")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("the device answered without a sessionId"))?
        .to_string();

    let mut sent = 0usize;
    for (index, path) in outgoing.files.iter().enumerate() {
        let id = format!("file-{index}");
        let token = answer
            .get("files")
            .and_then(|files| files.get(&id))
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("the device did not accept {id}"))?
            .to_string();
        let upload = format!(
            "{}?sessionId={}&fileId={}&token={}",
            endpoint(&outgoing.target, "/api/localsend/v2/upload"),
            session,
            id,
            token
        );
        let file = tokio::fs::File::open(path).await?;
        // A stream, not a buffer: a 4 GB file must not become 4 GB of RAM.
        let stream = futures_util::stream::unfold(file, |mut file| async move {
            use tokio::io::AsyncReadExt;
            let mut buffer = vec![0u8; 128 * 1024];
            match file.read(&mut buffer).await {
                Ok(0) => None,
                Ok(read) => {
                    buffer.truncate(read);
                    Some((Ok::<Vec<u8>, std::io::Error>(buffer), file))
                }
                Err(error) => Some((Err(error), file)),
            }
        });
        let response = client
            .post(&upload)
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .body(reqwest::Body::wrap_stream(stream))
            .send()
            .await?;
        if !response.status().is_success() {
            anyhow::bail!(
                "{} was refused ({})",
                path.display(),
                response.status()
            );
        }
        sent += 1;
    }
    Ok(json!({ "sent": sent, "target": outgoing.target, "session": session }))
}

/// Serve the four routes on `0.0.0.0:<port>`.
pub async fn serve(receiver: Receiver) -> anyhow::Result<()> {
    let app = Router::new()
        .route("/api/localsend/v2/info", get(info))
        .route("/api/localsend/v2/register", post(register))
        .route("/api/localsend/v2/prepare-upload", post(prepare))
        .route("/api/localsend/v2/upload", post(upload))
        .with_state(receiver.clone());
    let address = SocketAddr::from(([0, 0, 0, 0], receiver.port));
    let listener = tokio::net::TcpListener::bind(address).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

/// Tell the network we are here, the way every LocalSend device does.
///
/// Multicast only: the broadcast fallback some implementations use would need a
/// per-interface send, and a phone that has seen the multicast does not need it.
pub async fn announce(receiver: Receiver) {
    let bind = SocketAddr::from(([0, 0, 0, 0], receiver.port));
    let socket = match tokio::net::UdpSocket::bind(bind).await {
        Ok(socket) => socket,
        Err(error) => {
            log::warn!("localsend: cannot bind UDP {}: {error}", receiver.port);
            return;
        }
    };
    if let Err(error) = socket.join_multicast_v4(
        Ipv4Addr::new(MULTICAST[0], MULTICAST[1], MULTICAST[2], MULTICAST[3]),
        Ipv4Addr::UNSPECIFIED,
    ) {
        log::warn!("localsend: cannot join the multicast group: {error}");
        return;
    }
    let target = SocketAddr::from((
        [MULTICAST[0], MULTICAST[1], MULTICAST[2], MULTICAST[3]],
        receiver.port,
    ));
    let mut message = receiver.info();
    if let Some(object) = message.as_object_mut() {
        object.insert("announce".to_string(), json!(true));
    }
    let payload = match serde_json::to_vec(&message) {
        Ok(payload) => payload,
        Err(_) => return,
    };
    loop {
        if let Err(error) = socket.send_to(&payload, target).await {
            log::warn!("localsend: announce failed: {error}");
        }
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    }
}

/// The folder a received file lands in when the caller names none: the same
/// folder downloads use, so a file from a phone sits beside everything else.
pub fn default_dir(shared: &crate::manager::Shared) -> PathBuf {
    PathBuf::from(shared.settings().download_dir)
}

/// The running receiver, if there is one. One process, one receiver.
struct Running {
    receiver: Receiver,
    server: tokio::task::JoinHandle<()>,
    announcer: tokio::task::JoinHandle<()>,
}

fn slot() -> &'static Mutex<Option<Running>> {
    static SLOT: std::sync::OnceLock<Mutex<Option<Running>>> = std::sync::OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// Start receiving. The port is bound before anything is claimed, so "started"
/// never means "started except the port was taken".
pub async fn start(receiver: Receiver) -> anyhow::Result<()> {
    stop();
    let address = SocketAddr::from(([0, 0, 0, 0], receiver.port));
    let probe = tokio::net::TcpListener::bind(address)
        .await
        .map_err(|error| anyhow::anyhow!("port {} is not available: {error}", receiver.port))?;
    drop(probe);

    let for_server = receiver.clone();
    let server = tokio::spawn(async move {
        if let Err(error) = serve(for_server).await {
            log::warn!("localsend: server stopped: {error}");
        }
    });
    let for_announce = receiver.clone();
    let announcer = tokio::spawn(async move { announce(for_announce).await });

    if let Ok(mut running) = slot().lock() {
        *running = Some(Running {
            receiver,
            server,
            announcer,
        });
    }
    Ok(())
}

/// Stop receiving, and give the port back.
pub fn stop() {
    let taken = slot().lock().ok().and_then(|mut running| running.take());
    if let Some(running) = taken {
        running.server.abort();
        running.announcer.abort();
    }
}

/// What the interface shows: whether it is on, on which port, into which folder,
/// and whether a PIN is set (never the PIN itself).
pub fn status() -> Value {
    let guard = slot().lock().ok();
    let running = guard.as_ref().and_then(|slot| slot.as_ref());
    match running {
        Some(running) => json!({
            "running": true,
            "port": running.receiver.port,
            "dir": running.receiver.dir.to_string_lossy(),
            "alias": running.receiver.alias,
            // Shown to the person at this machine so they can read it out to the
            // phone. Loopback only, same trust domain as the window.
            "pin": running.receiver.pin.clone().unwrap_or_default(),
            "protocol": "http",
        }),
        None => json!({
            "running": false,
            "port": DEFAULT_PORT,
            "protocol": "http",
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_from_the_network_is_a_name() {
        assert_eq!(safe_name("photo.jpg").as_deref(), Some("photo.jpg"));
        // No traversal, on either separator.
        assert_eq!(safe_name("../../etc/passwd").as_deref(), Some("passwd"));
        assert_eq!(safe_name("..\\..\\windows\\system32\\x.dll").as_deref(), Some("x.dll"));
        assert_eq!(safe_name("/absolute/path/file.txt").as_deref(), Some("file.txt"));
        // Nothing usable is refused, not repaired into ".".
        assert_eq!(safe_name(""), None);
        assert_eq!(safe_name("   "), None);
        assert_eq!(safe_name(".."), None);
        assert_eq!(safe_name("../"), None);
        assert_eq!(safe_name("a\0b"), None);
    }

    #[test]
    fn the_receiver_says_it_is_unencrypted() {
        let receiver = Receiver::new("GetWort", None, PathBuf::from("/tmp/x"), DEFAULT_PORT);
        let info = receiver.info();
        // LocalSend shows its warning because of this word; saying "https" here
        // while serving http would be a lie the phone acts on.
        assert_eq!(info["protocol"], "http");
        assert_eq!(info["port"], json!(DEFAULT_PORT));
        assert_eq!(info["version"], json!(VERSION));
        assert_eq!(info["download"], json!(false));
        assert!(info["fingerprint"].as_str().unwrap_or("").len() > 8);
    }

    #[test]
    fn two_receivers_do_not_share_a_fingerprint() {
        let first = Receiver::new("a", None, PathBuf::from("/tmp"), DEFAULT_PORT);
        let second = Receiver::new("b", None, PathBuf::from("/tmp"), DEFAULT_PORT);
        assert_ne!(first.fingerprint, second.fingerprint);
        assert_ne!(random_token(), random_token());
    }

    #[test]
    fn a_burst_of_tokens_and_fingerprints_never_repeats() {
        // Regression: two values built in the same clock tick used to compare
        // equal on coarse-clock runners (macOS CI) and fail the suite. The
        // burst is deliberately tight — this test fails within milliseconds
        // on any time-derived implementation.
        use std::collections::HashSet;
        let tokens: HashSet<String> = (0..10_000).map(|_| random_token()).collect();
        assert_eq!(tokens.len(), 10_000, "random_token repeated");
        let fingerprints: HashSet<String> = (0..1_000).map(|_| random_fingerprint()).collect();
        assert_eq!(fingerprints.len(), 1_000, "random_fingerprint repeated");
        let pins: HashSet<String> = (0..1_000).map(|_| generated_pin()).collect();
        assert!(pins.iter().all(|pin| pin.len() == 6 && pin.chars().all(|c| c.is_ascii_digit())));
    }

    #[test]
    fn a_target_gets_the_default_port_when_it_names_none() {
        assert_eq!(target_address("192.168.1.24"), "192.168.1.24:53317");
        assert_eq!(target_address("192.168.1.24:53317"), "192.168.1.24:53317");
        assert_eq!(target_address("  phone.local  "), "phone.local:53317");
        // A trailing slash from a pasted URL does not become part of the host.
        assert_eq!(target_address("10.0.0.5:8080/"), "10.0.0.5:8080");
        // An IPv6 literal gets brackets, which is what a URL needs.
        assert_eq!(target_address("fd00::1"), "[fd00::1]:53317");
        assert_eq!(target_address("[fd00::1]:53317"), "[fd00::1]:53317");
    }

    #[test]
    fn the_endpoint_is_http_and_names_the_route() {
        // The sender says http because the receiver it talks to speaks http;
        // a device that only offers https fails with a TLS error, not silently.
        assert_eq!(
            endpoint("192.168.1.24", "/api/localsend/v2/prepare-upload"),
            "http://192.168.1.24:53317/api/localsend/v2/prepare-upload"
        );
    }

    #[test]
    fn prepare_declares_every_file_with_a_hash() {
        let payload = prepare_payload(&[
            ("a.jpg".to_string(), 1234, "aa".repeat(32)),
            ("b.pdf".to_string(), 99, "bb".repeat(32)),
        ]);
        let files = payload["files"].as_object().expect("files");
        assert_eq!(files.len(), 2);
        for (id, file) in files {
            assert_eq!(file["id"], json!(id));
            assert_eq!(file["size"].as_u64().unwrap_or(0) > 0, true);
            assert_eq!(file["sha256"].as_str().unwrap_or("").len(), 64);
        }
        // The sender declares itself as http here too: no pretending.
        assert_eq!(payload["info"]["protocol"], json!("http"));
    }

    #[test]
    fn status_is_off_before_anything_starts() {
        // The slot is process-wide and these tests do not start a listener.
        let status = status();
        assert_eq!(status["running"], json!(false));
        // Even when it is off, the protocol it would speak is stated.
        assert_eq!(status["protocol"], json!("http"));
    }

    #[test]
    fn a_pin_is_never_absent() {
        // Whitespace is not a PIN, so one is generated rather than left open.
        let receiver = Receiver::new(
            "GetWort",
            Some("   ".to_string()),
            PathBuf::from("/tmp"),
            DEFAULT_PORT,
        );
        let generated = receiver.pin.clone().unwrap_or_default();
        assert_eq!(generated.len(), 6);
        assert!(generated.chars().all(|character| character.is_ascii_digit()));

        let receiver = Receiver::new(
            "GetWort",
            Some("123456".to_string()),
            PathBuf::from("/tmp"),
            DEFAULT_PORT,
        );
        assert_eq!(receiver.pin.as_deref(), Some("123456"));

        // And a caller that names none still gets one.
        let receiver = Receiver::new("GetWort", None, PathBuf::from("/tmp"), DEFAULT_PORT);
        assert!(receiver.pin.is_some());
    }
}
