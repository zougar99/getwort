//! Quarantine over HTTP, Issue #56 / R-10.
//!
//! The desktop UI is the only caller with a reason to decide anything here,
//! so this suite exercises exactly what it would do: complete a download,
//! move its file into quarantine, prove the bytes, restore them, tamper with
//! an entry, refuse the restore, then delete it. Nothing is automatic.
//!
//! The scanner stub is unix-only (the same shape as tests/engine.rs); the rest
//! of the suite runs anywhere a CI runner does.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use getwort_engine::manager::{AddInput, Shared};
use getwort_engine::types::Status;
use getwort_engine::{start_server, StartOptions};
use serde_json::json;

// ------------------------------------------------------------ source server

struct TestFile {
    data: Vec<u8>,
}

async fn serve_file(State(file): State<Arc<TestFile>>) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, file.data.len())
        .body(Body::from(file.data.clone()))
        .unwrap()
}

async fn spawn_source(data: Vec<u8>) -> String {
    let file = Arc::new(TestFile { data });
    let router = Router::new().route("/file.bin", get(serve_file)).with_state(file);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    format!("http://{address}")
}

fn work_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "getwort-quarantine-it-{name}-{}-{}",
        std::process::id(),
        getwort_engine::util::now_ms()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn payload(size: usize) -> Vec<u8> {
    (0..size)
        .map(|index| ((index as u64).wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect()
}

/// The engine stores the *canonical* path of the quarantined file (see
/// quarantine_in), so the API reports the canonical spelling — which differs
/// from the engine's `file_path` on platforms where the temp dir is a symlink
/// (macOS /var → /private/var) or where canonicalize expands short names /
/// verbatim prefixes (Windows). Compare against the canonical parent joined
/// with the file name, not against the raw spelling. The file is gone from
/// `file_path` by then, so canonicalize the parent only.
fn canonical_string(path: &str) -> String {
    let path = PathBuf::from(path);
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => std::fs::canonicalize(parent)
            .unwrap_or_else(|_| parent.to_path_buf())
            .join(name)
            .to_string_lossy()
            .to_string(),
        _ => path.to_string_lossy().to_string(),
    }
}

async fn engine(root: &PathBuf) -> getwort_engine::RunningServer {
    start_server(StartOptions {
        port: 0,
        host: "127.0.0.1".to_string(),
        data_dir: Some(root.join("data")),
        desktop: false,
        store: None,
    })
    .await
    .expect("engine should start")
}

/// Same client contract as tests/engine.rs: presents the token when the
/// install has one, no test-only shortcuts.
fn authed_client(root: &PathBuf) -> reqwest::Client {
    let mut builder = reqwest::Client::builder();
    if let Some(token) = getwort_engine::store::read_token(&root.join("data")) {
        let mut headers = reqwest::header::HeaderMap::new();
        if let Ok(value) = reqwest::header::HeaderValue::from_str(&format!("Bearer {token}")) {
            headers.insert(reqwest::header::AUTHORIZATION, value);
        }
        builder = builder.default_headers(headers);
    }
    builder.build().expect("client builds")
}

fn add_download(
    shared: &Arc<Shared>,
    url: String,
    dir: &PathBuf,
) -> getwort_engine::types::Download {
    shared
        .add(AddInput {
            url,
            mirrors: Vec::new(),
            priority: None,
            limit: None,
            max_retries: None,
            dir: Some(dir.to_string_lossy().to_string()),
            file_name: None,
            connections: Some(2),
            checksum: None,
            checksum_type: None,
            headers: None,
            start: true,
        })
        .expect("download should be accepted")
}

async fn wait_for(shared: &Arc<Shared>, id: &str, wanted: Status) -> bool {
    for _ in 0..1200 {
        if let Some(download) = shared.get(id) {
            if download.status == wanted {
                return true;
            }
            if matches!(download.status, Status::Failed | Status::Canceled)
                && wanted != Status::Failed
            {
                return false;
            }
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    false
}

#[tokio::test]
async fn quarantine_restore_delete_via_http() {
    let root = work_dir("flow");
    let server = engine(&root).await;
    let client = authed_client(&root);
    let source = spawn_source(payload(120_000)).await;

    let record = add_download(&server.shared, format!("{source}/file.bin"), &root);
    assert!(wait_for(&server.shared, &record.id, Status::Completed).await, "download completes");
    let file_path = record.file_path.clone();
    assert!(std::path::Path::new(&file_path).is_file());

    // Move it in. The UI asks for this by download id — never by path.
    let response = client
        .post(format!("{}/api/quarantine", server.url))
        .json(&json!({ "downloadId": record.id }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200, "quarantine accepted");
    let body: serde_json::Value = response.json().await.unwrap();
    let entry_id = body["entry"]["id"].as_str().expect("entry id").to_string();
    // The engine stores the canonical spelling of the source path; on macOS and
    // Windows that differs from `file_path` (see canonical_string).
    let expected_original = canonical_string(&file_path);
    assert_eq!(
        body["entry"]["originalPath"].as_str().unwrap(),
        expected_original,
        "originalPath is the canonical spelling"
    );
    assert!(!std::path::Path::new(&file_path).exists(), "the file is moved, not deleted");

    // Listed, hash intact.
    let listing: serde_json::Value = client
        .get(format!("{}/api/quarantine", server.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let entries = listing["entries"].as_array().expect("entries array");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["id"].as_str().unwrap(), entry_id);
    assert_eq!(entries[0]["sizeOk"], true);
    assert_eq!(entries[0]["orphan"], false);

    // Verify says the same thing without moving anything.
    let verify: serde_json::Value = client
        .post(format!("{}/api/quarantine/verify", server.url))
        .json(&json!({ "id": entry_id }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(verify["integrity"]["sizeOk"], true);
    assert_eq!(verify["integrity"]["sha256Ok"], true);

    // Restore brings the bytes back to the original path, create-new.
    let restore: serde_json::Value = client
        .post(format!("{}/api/quarantine/restore", server.url))
        .json(&json!({ "id": entry_id }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(restore["path"].as_str().unwrap(), expected_original);
    assert!(std::path::Path::new(&file_path).is_file());
    let listing: serde_json::Value = client
        .get(format!("{}/api/quarantine", server.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listing["entries"].as_array().unwrap().len(), 0);

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_tampered_entry_refuses_restore_but_deletes() {
    let root = work_dir("tampered");
    let server = engine(&root).await;
    let client = authed_client(&root);
    let source = spawn_source(payload(64_000)).await;

    let record = add_download(&server.shared, format!("{source}/file.bin"), &root);
    assert!(wait_for(&server.shared, &record.id, Status::Completed).await);
    let file_path = record.file_path.clone();

    let response = client
        .post(format!("{}/api/quarantine", server.url))
        .json(&json!({ "downloadId": record.id }))
        .send()
        .await
        .unwrap();
    let entry_id = response.json::<serde_json::Value>().await.unwrap()["entry"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    // Corrupt the stored bytes.
    let stored = root.join("data").join("quarantine").join(&entry_id);
    std::fs::write(&stored, b"tampered").unwrap();

    let refused = client
        .post(format!("{}/api/quarantine/restore", server.url))
        .json(&json!({ "id": entry_id, "dest": file_path }))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status().as_u16(), 400, "a mismatched entry is never restored");
    assert!(!std::path::Path::new(&file_path).exists(), "the refusal left nothing behind");

    // The user can still decide to be rid of it.
    let deleted = client
        .post(format!("{}/api/quarantine/delete", server.url))
        .json(&json!({ "id": entry_id }))
        .send()
        .await
        .unwrap();
    assert_eq!(deleted.status().as_u16(), 200);
    let listing: serde_json::Value = client
        .get(format!("{}/api/quarantine", server.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listing["entries"].as_array().unwrap().len(), 0);

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn an_existing_destination_is_never_overwritten() {
    let root = work_dir("noclobber");
    let server = engine(&root).await;
    let client = authed_client(&root);
    let source = spawn_source(payload(32_000)).await;

    let record = add_download(&server.shared, format!("{source}/file.bin"), &root);
    assert!(wait_for(&server.shared, &record.id, Status::Completed).await);

    let quarantined = client
        .post(format!("{}/api/quarantine", server.url))
        .json(&json!({ "downloadId": record.id }))
        .send()
        .await
        .unwrap();
    let entry_id = quarantined.json::<serde_json::Value>().await.unwrap()["entry"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    // Something now occupies the restore destination.
    let occupant = root.join("occupied-by-something.txt");
    std::fs::write(&occupant, b"do not overwrite").unwrap();

    let dest = occupant.to_string_lossy().to_string();
    let refused = client
        .post(format!("{}/api/quarantine/restore", server.url))
        .json(&json!({ "id": entry_id, "dest": dest }))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status().as_u16(), 400, "create-new, never overwrite");
    assert_eq!(std::fs::read(&occupant).unwrap(), b"do not overwrite");

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn unknown_ids_and_bad_decisions_are_refused() {
    let root = work_dir("refused");
    let server = engine(&root).await;
    let client = authed_client(&root);

    // Nothing here decides on its own: a bogus download id cannot move a file.
    let bogus = client
        .post(format!("{}/api/quarantine", server.url))
        .json(&json!({ "downloadId": "no-such-download-anywhere" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bogus.status().as_u16(), 404, "an unknown download id is a 404, not a move");

    for (route, payload) in [
        ("/api/quarantine/verify", json!({ "id": "../state" })),
        ("/api/quarantine/restore", json!({ "id": "no-such-entry-anywhere" })),
        ("/api/quarantine/delete", json!({ "id": "../state" })),
    ] {
        let response = client
            .post(format!("{}{route}", server.url))
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 400, "{route} must refuse {payload}");
    }

    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn an_infected_verdict_guides_the_quarantine_decision() {
    let root = work_dir("infected");
    let server = engine(&root).await;
    let client = authed_client(&root);
    let source = spawn_source(payload(80_000)).await;

    // Scanner stub that finds something: exit 1 is ClamAV's "infected".
    let scripts = root.join("scanners");
    std::fs::create_dir_all(&scripts).unwrap();
    let scanner = scripts.join("bad.sh");
    std::fs::write(&scanner, "#!/bin/sh\necho FOUND: testvirus; exit 1\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&scanner, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    server.shared.update_settings(&json!({
        "scanOnComplete": true,
        "scanCommand": format!("{} {{file}}", scanner.display()),
    }));

    let record = add_download(&server.shared, format!("{source}/file.bin"), &root);
    assert!(wait_for(&server.shared, &record.id, Status::Completed).await);
    assert!(
        wait_for_scan(&server.shared, &record.id).await,
        "the scanner ran and the verdict landed on the row"
    );

    // The row says infected and the file was NOT deleted (Prism §M9).
    let flagged = server.shared.get(&record.id).unwrap();
    assert!(std::path::Path::new(&flagged.file_path).is_file());
    assert!(matches!(
        flagged.scan,
        Some(getwort_engine::types::ScanVerdict::Infected { .. })
    ));

    let quarantine: serde_json::Value = client
        .post(format!("{}/api/quarantine", server.url))
        .json(&json!({ "downloadId": record.id }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(quarantine["entry"]["reason"].as_str().unwrap(), "antivirus");
    assert_eq!(
        quarantine["entry"]["detail"].as_str().unwrap(),
        "FOUND: testvirus"
    );
    assert_eq!(quarantine["entry"]["sourceId"].as_str().unwrap(), record.id);

    let _ = std::fs::remove_dir_all(&root);
}

async fn wait_for_scan(shared: &Arc<Shared>, id: &str) -> bool {
    for _ in 0..600 {
        if shared.get(id).and_then(|d| d.scan).is_some() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    false
}
