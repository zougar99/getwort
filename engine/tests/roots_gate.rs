//! SEC-05 / matrix A3: the destination confinement gate, end to end.
//!
//! `approvedDownloadRoots` armed (absolute dirs) refuses any `dir` outside
//! the approved roots with a 400 — on the create path, before a download
//! record exists — and the same roots govern "open folder" on the settings
//! path. Empty list = the documented open gate (the default before anything
//! arms it). New-file test; nothing else is touched.

use axum::{body::Body, http::StatusCode, response::Response, routing::get, Router};
use getwort_engine::{start_server, StartOptions};
use serde_json::json;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

fn work_dir(name: &str) -> PathBuf {
    static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "getwort-it-roots-{name}-{}-{nanos}-{}",
        std::process::id(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn payload(size: usize) -> Vec<u8> {
    vec![7u8; size]
}

async fn spawn_source(data: Vec<u8>) -> String {
    let router = Router::new().route(
        "/file.bin",
        get(move || {
            let data = data.clone();
            async move {
                Response::builder()
                    .status(StatusCode::OK)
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

/// See approvals.rs: presents the engine's token when this install has one —
/// the token file, the same channel the CLI uses.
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

fn oneshot() -> &'static OnceLock<()> {
    static ONCE: OnceLock<()> = OnceLock::new();
    &ONCE
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn approved_roots_gate_retargets_and_opens() {
    let root = work_dir("gate");
    let allowed = work_dir("allowed");
    let base = spawn_source(payload(1024)).await;
    let server = engine(&root).await;
    let client = authed_client(&root);
    let url = format!("{base}/file.bin");
    let api = |path: &str| format!("{}{path}", server.url.trim_end_matches('/'));

    // 1) Gate open by default: an outside path is accepted (start:false so the
    //    test leaves no bytes behind).
    let response = client
        .post(api("/api/downloads"))
        .json(&json!({ "url": url, "dir": "/etc", "start": false }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status().as_u16(), 200, "gate open must accept");

    // 2) Arm the confinement: only `allowed` is a valid destination.
    let response = client
        .patch(api("/api/settings"))
        .json(&json!({ "approvedDownloadRoots": [allowed.to_string_lossy()] }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status().as_u16(), 200, "arming the roots must succeed");

    // 3) A destination outside the roots is refused before a record exists.
    let response = client
        .post(api("/api/downloads"))
        .json(&json!({ "url": url, "dir": "/etc", "start": false }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status().as_u16(), 400, "outside root must be refused");
    let body: serde_json::Value = response.json().await.expect("json answer");
    assert!(
        body["error"].as_str().unwrap_or_default().contains("destination refused"),
        "the refusal must say why: {body}"
    );

    // 3b) Dot-dot escapes do not help either.
    let escape = allowed.join("..").join("elsewhere");
    let response = client
        .post(api("/api/downloads"))
        .json(&json!({ "url": url, "dir": escape.to_string_lossy(), "start": false }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status().as_u16(), 400, "dot-dot escape must be refused");

    // 4) Inside the roots is accepted again.
    let inner = allowed.join("inner");
    std::fs::create_dir_all(&inner).unwrap();
    let response = client
        .post(api("/api/downloads"))
        .json(&json!({ "url": url, "dir": inner.to_string_lossy(), "start": false }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status().as_u16(), 200, "inside root must be accepted");

    // 5) "Open folder" on the settings path obeys the same gate.
    let response = client
        .post(api("/api/open"))
        .json(&json!({ "target": "folder", "path": "/etc" }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status().as_u16(), 400, "open outside root must be refused");

    // 5b) SEC-09: the same armed gate covers the fs surfaces.
    let response = client
        .get(api("/api/browse?path=/etc"))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status().as_u16(), 403, "browse outside root refused");

    let response = client
        .get(api(&format!("/api/browse?path={}", inner.to_string_lossy())))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status().as_u16(), 200, "browse inside root allowed");

    let response = client
        .get(api("/api/space?path=/etc"))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status().as_u16(), 403, "space outside root refused");

    let inner_file = inner.join("probe.txt");
    std::fs::write(&inner_file, b"getwort").unwrap();
    let response = client
        .post(api("/api/tools/hash"))
        .json(&json!({ "path": "/etc/passwd", "algorithm": "sha256" }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status().as_u16(), 403, "hash outside root refused");

    let response = client
        .post(api("/api/tools/hash"))
        .json(&json!({ "path": inner_file.to_string_lossy(), "algorithm": "sha256" }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status().as_u16(), 200, "hash inside root allowed");

    // 5c) SEC-14/R-07: the refusal is pushed on the event stream, not just
    //     returned as a 400.
    let mut events = server.shared.events.subscribe();
    let response = client
        .post(api("/api/downloads"))
        .json(&json!({ "url": url, "dir": "/etc", "start": false }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status().as_u16(), 400);
    let mut saw_toast = false;
    for _ in 0..12 {
        match tokio::time::timeout(Duration::from_millis(500), events.recv()).await {
            Ok(Ok(message)) => {
                if message.contains("Destination refused") {
                    saw_toast = true;
                    break;
                }
            }
            Ok(Err(_)) | Err(_) => {}
        }
    }
    assert!(saw_toast, "the armed refusal must be toasted on the event stream");

    // 6) Disarm: the open gate returns. (The armed state must never strand
    //    the user — removing the roots is an authenticated settings write.)
    let response = client
        .patch(api("/api/settings"))
        .json(&json!({ "approvedDownloadRoots": [] }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status().as_u16(), 200);
    let response = client
        .post(api("/api/downloads"))
        .json(&json!({ "url": url, "dir": "/etc", "start": false }))
        .send()
        .await
        .expect("request completes");
    assert_eq!(response.status().as_u16(), 200, "disarmed gate must accept again");

    let _ = oneshot();
    let _ = Duration::from_millis(1); // keep the import honest if edited later
}
