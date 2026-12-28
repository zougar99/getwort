//! SEC-08/A6 boundary: installing the native messaging host is a user
//! decision. This endpoint must write nothing by itself — it queues an
//! approval bound to exactly the extension id the caller asked for, and only
//! a decision consumes it. Approving in this test would write into this
//! machine's browser profile directories, so the test stops at the boundary:
//! queue, inspect, deny — and nothing is ever written.

use getwort_engine::{start_server, StartOptions};
use serde_json::json;
use std::path::PathBuf;
use std::time::Duration;

fn work_dir(name: &str) -> PathBuf {
    static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "getwort-it-native-{name}-{}-{nanos}-{}",
        std::process::id(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn native_install_queues_an_approval_and_writes_nothing() {
    let root = work_dir("gate");
    let server = engine(&root).await;
    let client = authed_client(&root);
    let api = |path: &str| format!("{}{path}", server.url.trim_end_matches('/'));

    // A plausible Chrome extension id (32 letters a-p).
    let extension_id = "a".repeat(32);

    // 1) The endpoint does not install; it queues.
    let response = client
        .post(api("/api/native/install"))
        .json(&json!({ "extensionId": extension_id }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status().as_u16(), 200);
    let body: serde_json::Value = response.json().await.expect("json answer");
    assert_eq!(body["pending"], json!(true), "install must not happen inline: {body}");
    assert!(
        body.get("written").is_none() || body["written"].as_array().map(|w| w.is_empty()).unwrap_or(true),
        "no manifest may be written inline: {body}"
    );
    let approval_id = body["approvalId"].as_str().expect("approval id present").to_string();

    // 2) The dock can see it, bound to exactly what was asked.
    let response = client
        .get(api("/api/approvals"))
        .send()
        .await
        .expect("request completes");
    let body: serde_json::Value = response.json().await.expect("json answer");
    let approvals = body["approvals"].as_array().cloned().unwrap_or_default();
    let listed = approvals.iter().find(|entry| entry["id"] == json!(approval_id));
    assert!(listed.is_some(), "pending approval must be listed: {body}");
    let listed = listed.unwrap();
    assert_eq!(listed["action"], json!("native-install"));
    assert!(
        listed["argvDisplay"].as_str().unwrap_or_default().contains(&extension_id),
        "the approval must name the exact extension id: {listed}"
    );

    // 3) An unusable id is refused before anything is queued.
    let response = client
        .post(api("/api/native/install"))
        .json(&json!({ "extensionId": "not a valid id!" }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status().as_u16(), 400);

    // 4) Deny consumes it; a second decision is replay and refused.
    let response = client
        .post(api(&format!("/api/approvals/{approval_id}/deny")))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status().as_u16(), 200);
    let response = client
        .post(api(&format!("/api/approvals/{approval_id}/deny")))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status().as_u16(), 409, "replaying a decision must be refused");

    let response = client
        .get(api("/api/approvals"))
        .send()
        .await
        .expect("request completes");
    let body: serde_json::Value = response.json().await.expect("json answer");
    let remaining = body["approvals"].as_array().cloned().unwrap_or_default();
    assert!(
        !remaining.iter().any(|entry| entry["id"] == json!(approval_id)),
        "a decided approval must be gone: {body}"
    );

    let _ = Duration::from_millis(1); // keep Duration import if edited later
}
