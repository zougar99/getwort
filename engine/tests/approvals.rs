//! End-to-end approval flow (SEC-08 / SEC-11, audit F-20): a completion command
//! the user configured is never executed by itself — it becomes a pending
//! approval, and only an explicit decision runs it.
//!
//! New-file test; the committed `engine.rs` suite is untouched. Runs against a
//! real engine on a real socket with a real (local) source server, like
//! `engine.rs` — nothing is mocked.

use axum::{body::Body, response::Response, routing::get, Router};
use getwort_engine::types::Status;
use getwort_engine::{start_server, StartOptions};
use getwort_engine::manager::{AddInput, Shared};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

fn work_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "getwort-it-approvals-{name}-{}-{}",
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

async fn spawn_source(data: Vec<u8>) -> String {
    let router = Router::new().route(
        "/file.bin",
        get(move || {
            let data = data.clone();
            async move {
                Response::builder()
                    .status(axum::http::StatusCode::OK)
                    .header(axum::http::header::CONTENT_LENGTH, data.len())
                    .body(Body::from(data))
                    .unwrap()
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    format!("http://{address}")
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

/// A client that presents the engine's API token when this install has one
/// (the mandatory-auth candidate build mints one at startup; the committed
/// default mints none). Same channel the CLI uses — the token file — never a
/// test-only shortcut.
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

fn add_download(shared: &Arc<Shared>, url: String, dir: &PathBuf) -> getwort_engine::types::Download {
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

async fn wait_for_status(shared: &Arc<Shared>, id: &str, wanted: Status) -> bool {
    for _ in 0..1200 {
        if let Some(download) = shared.get(id) {
            if download.status == wanted {
                return true;
            }
            if matches!(download.status, Status::Failed | Status::Canceled) {
                return false;
            }
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    false
}

async fn http_json(
    client: &reqwest::Client,
    method: &str,
    url: &str,
    body: Option<serde_json::Value>,
) -> (u16, serde_json::Value) {
    let request = match method {
        "GET" => client.get(url),
        "POST" => client.post(url),
        "PATCH" => client.patch(url),
        _ => panic!("unsupported method {method}"),
    };
    let request = match body {
        Some(json_body) => request.json(&json_body),
        None => request,
    };
    let response = request.send().await.expect("request should complete");
    let status = response.status().as_u16();
    let text = response.text().await.unwrap_or_default();
    let json = serde_json::from_str(&text).unwrap_or(json!({ "raw": text }));
    (status, json)
}

/// The full loop: arm through the settings API, finish a download, see the
/// pending approval on the approvals endpoint, approve it, watch the bound
/// command run — and nothing before the approval.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_completion_command_runs_only_after_an_explicit_approval() {
    let root = work_dir("approve");
    let base = spawn_source(payload(64 * 1024)).await;
    let server = engine(&root).await;
    let client = authed_client(&root);
    let api = server.url.trim_end_matches('/').to_string();

    // Arm the hook through the same API a browser tab uses.
    let sentinel = root.join("sentinel-approve-ran");
    let (status, _) = http_json(
        &client,
        "PATCH",
        &format!("{api}/api/settings"),
        Some(json!({ "onCompleteCommand": format!("touch {}", sentinel.display()) })),
    )
    .await;
    assert_eq!(status, 200, "the settings write itself is the open default today");

    let record = add_download(&server.shared, format!("{base}/file.bin"), &root);
    assert!(
        wait_for_status(&server.shared, &record.id, Status::Completed).await,
        "the download should finish"
    );

    // The approval appears on the endpoint the UI dock reads.
    let mut approval_id = String::new();
    for _ in 0..1200 {
        let (status, body) = http_json(&client, "GET", &format!("{api}/api/approvals"), None).await;
        if status == 200 {
            if let Some(entry) = body
                .get("approvals")
                .and_then(|list| list.as_array())
                .and_then(|list| list.first())
            {
                approval_id = entry
                    .get("id")
                    .and_then(|id| id.as_str())
                    .unwrap_or_default()
                    .to_string();
                let source = entry.get("source").and_then(|s| s.as_str()).unwrap_or_default();
                let argv = entry.get("argv").and_then(|a| a.as_array()).cloned().unwrap_or_default();
                assert_eq!(source, "on-complete-command");
                assert_eq!(argv.first().and_then(|s| s.as_str()), Some("touch"));
                assert!(argv.iter().any(|part| {
                    part.as_str().map(|p| p.contains("sentinel-approve-ran")).unwrap_or(false)
                }));
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(!approval_id.is_empty(), "the completion command should be queued for approval");

    // Until the human decides, nothing has run.
    assert!(
        !sentinel.exists(),
        "the completion command must not run before the approval is granted"
    );

    // Approve: the bound argv runs.
    let (status, _) = http_json(
        &client,
        "POST",
        &format!("{api}/api/approvals/{approval_id}/approve"),
        None,
    )
    .await;
    assert_eq!(status, 200, "approve should be accepted");

    let mut ran = false;
    for _ in 0..1200 {
        if sentinel.exists() {
            ran = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(ran, "the approved command should have exec'd");

    // The decision was single-use: replaying approve is refused with 409.
    let (status, _) = http_json(
        &client,
        "POST",
        &format!("{api}/api/approvals/{approval_id}/approve"),
        None,
    )
    .await;
    assert_eq!(status, 409, "a decided approval cannot be replayed");

    // And the pending list is empty again.
    let (status, body) = http_json(&client, "GET", &format!("{api}/api/approvals"), None).await;
    assert_eq!(status, 200);
    assert_eq!(
        body.get("approvals").and_then(|list| list.as_array()).map(|l| l.len()),
        Some(0),
        "no approvals should remain pending"
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// The same flow, decided the other way: deny, and the command never runs;
/// the decision is equally single-use.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_denied_completion_command_never_runs() {
    let root = work_dir("deny");
    let base = spawn_source(payload(64 * 1024)).await;
    let server = engine(&root).await;
    let client = authed_client(&root);
    let api = server.url.trim_end_matches('/').to_string();

    let sentinel = root.join("sentinel-deny-ran");
    let (status, _) = http_json(
        &client,
        "PATCH",
        &format!("{api}/api/settings"),
        Some(json!({ "onCompleteCommand": format!("touch {}", sentinel.display()) })),
    )
    .await;
    assert_eq!(status, 200);

    let record = add_download(&server.shared, format!("{base}/file.bin"), &root);
    assert!(wait_for_status(&server.shared, &record.id, Status::Completed).await);

    let mut approval_id = String::new();
    for _ in 0..1200 {
        let (status, body) = http_json(&client, "GET", &format!("{api}/api/approvals"), None).await;
        if status == 200 {
            if let Some(entry) = body
                .get("approvals")
                .and_then(|list| list.as_array())
                .and_then(|list| list.first())
            {
                approval_id = entry
                    .get("id")
                    .and_then(|id| id.as_str())
                    .unwrap_or_default()
                    .to_string();
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(!approval_id.is_empty(), "the completion command should be queued for approval");

    let (status, _) = http_json(
        &client,
        "POST",
        &format!("{api}/api/approvals/{approval_id}/deny"),
        None,
    )
    .await;
    assert_eq!(status, 200, "deny should be accepted");

    // Give the engine every chance to (wrongly) run it.
    tokio::time::sleep(Duration::from_millis(750)).await;
    assert!(
        !sentinel.exists(),
        "a denied command must never execute"
    );

    // Approving after a deny is refused — the record is gone either way.
    let (status, _) = http_json(
        &client,
        "POST",
        &format!("{api}/api/approvals/{approval_id}/approve"),
        None,
    )
    .await;
    assert_eq!(status, 409, "a denied approval cannot be replayed as an approve");

    let _ = std::fs::remove_dir_all(&root);
}
