//! End-to-end tests: a real engine against a real (local) HTTP server.
//!
//! Each test spins up its own engine on port 0 and its own source server, so
//! they can run in parallel.

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use getwort_engine::manager::{AddInput, Shared};
use getwort_engine::store::Store;
use getwort_engine::types::Status;
use getwort_engine::{start_server, StartOptions};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;

// ------------------------------------------------------------ source server

struct TestFile {
    data: Vec<u8>,
    honor_ranges: bool,
}

async fn serve_file(State(file): State<Arc<TestFile>>, headers: HeaderMap) -> Response {
    let total = file.data.len();
    let range = headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.to_string());

    if let (Some(range), true) = (range, file.honor_ranges) {
        if let Some(spec) = range.trim().strip_prefix("bytes=") {
            let (start, end) = spec.split_once('-').unwrap_or((spec, ""));
            let start: usize = start.trim().parse().unwrap_or(0);
            let last = total.saturating_sub(1);
            let end: usize = if end.trim().is_empty() {
                last
            } else {
                end.trim().parse::<usize>().unwrap_or(last).min(last)
            };

            if start >= total {
                return Response::builder()
                    .status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(header::CONTENT_RANGE, format!("bytes */{total}"))
                    .body(Body::empty())
                    .unwrap();
            }

            let slice = file.data[start..=end].to_vec();
            return Response::builder()
                .status(StatusCode::PARTIAL_CONTENT)
                .header(
                    header::CONTENT_RANGE,
                    format!("bytes {start}-{end}/{total}"),
                )
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::CONTENT_LENGTH, slice.len())
                .header(header::USER_AGENT, "")
                .body(Body::from(slice))
                .unwrap();
        }
    }

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, total)
        .body(Body::from(file.data.clone()))
        .unwrap()
}

async fn spawn_source(data: Vec<u8>, honor_ranges: bool) -> String {
    let file = Arc::new(TestFile { data, honor_ranges });
    let router = Router::new()
        .route("/file.bin", get(serve_file))
        .with_state(file);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    format!("http://{address}")
}

// ------------------------------------------------------------------ helpers

fn work_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "getwort-it-{name}-{}-{}",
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

async fn engine(root: &PathBuf) -> getwort_engine::RunningServer {
    engine_with_store(root, None).await
}

/// The same engine, with the backend chosen explicitly (Stage 1, #34): passed
/// through `StartOptions` rather than an environment variable, so a test that
/// asks for SQLite cannot race the tests that assume JSON.
async fn engine_with_store(root: &PathBuf, store: Option<&str>) -> getwort_engine::RunningServer {
    start_server(StartOptions {
        port: 0,
        host: "127.0.0.1".to_string(),
        data_dir: Some(root.join("data")),
        desktop: false,
        store: store.map(str::to_string),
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

/// Seed a data directory with an explicit gate state so a test does not depend
/// on the build-time default the binary was compiled with. Persisted settings
/// override the default, and a seeded gate-down install mints no token at
/// startup.
fn seed_auth_gate(root: &PathBuf, auth_required: bool) {
    let data = root.join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(
        data.join("state.json"),
        format!(
            r#"{{"version":1,"settings":{{"authRequired":{auth_required}}},"downloads":[],"all_time_downloaded":0}}"#,
        ),
    )
    .unwrap();
}

fn add_download(
    shared: &Arc<Shared>,
    url: String,
    dir: &PathBuf,
    connections: u32,
    checksum: Option<String>,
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
            connections: Some(connections),
            checksum,
            checksum_type: Some("sha256".to_string()),
            headers: None,
            start: true,
        })
        .expect("download should be accepted")
}


fn add_with(
    shared: &Arc<Shared>,
    url: String,
    mirrors: Vec<String>,
    dir: &PathBuf,
    connections: u32,
    priority: Option<u8>,
    limit: Option<u64>,
    start: bool,
) -> getwort_engine::types::Download {
    shared
        .add(AddInput {
            url,
            mirrors,
            priority,
            limit,
            max_retries: None,
            dir: Some(dir.to_string_lossy().to_string()),
            file_name: None,
            connections: Some(connections),
            checksum: None,
            checksum_type: None,
            headers: None,
            start,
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

async fn wait_until(predicate: impl Fn() -> bool) -> bool {
    for _ in 0..1200 {
        if predicate() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    false
}

// -------------------------------------------------------------------- tests

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn downloads_a_file_over_parallel_segments() {
    let data = payload(2_500_000);
    let base = spawn_source(data.clone(), true).await;
    let root = work_dir("segments");
    let server = engine(&root).await;
    let target = root.join("out");
    std::fs::create_dir_all(&target).unwrap();

    let source = root.join("source.bin");
    std::fs::write(&source, &data).unwrap();
    let expected =
        getwort_engine::job::hash_file(source.to_string_lossy().as_ref(), "sha256").unwrap();

    let download = add_download(
        &server.shared,
        format!("{base}/file.bin"),
        &target,
        8,
        Some(expected.clone()),
    );

    assert!(
        wait_for(&server.shared, &download.id, Status::Completed).await,
        "download did not complete: {:?}",
        server.shared.get(&download.id).map(|item| (item.status, item.error))
    );

    let finished = server.shared.get(&download.id).unwrap();
    assert_eq!(finished.size, data.len() as u64);
    assert_eq!(finished.downloaded, data.len() as u64);
    assert_eq!(finished.verified, Some(true));
    assert!(finished.segments.len() > 1, "expected parallel segments");
    assert!(finished.resumable);
    assert!(
        !std::path::Path::new(&finished.part_path).exists(),
        "the .part file should be renamed away"
    );

    let written = std::fs::read(&finished.file_path).unwrap();
    assert_eq!(written.len(), data.len());
    assert_eq!(
        getwort_engine::job::hash_file(&finished.file_path, "sha256").unwrap(),
        expected
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pauses_and_resumes_without_losing_bytes() {
    let data = payload(4_000_000);
    let base = spawn_source(data.clone(), true).await;
    let root = work_dir("pause");
    let server = engine(&root).await;
    let target = root.join("out");
    std::fs::create_dir_all(&target).unwrap();

    // Slow the engine down so the pause lands mid-download.
    server.shared.update_settings(&json!({ "speedLimit": 1_048_576 }));

    let download = add_download(&server.shared, format!("{base}/file.bin"), &target, 4, None);

    let shared = server.shared.clone();
    let id = download.id.clone();
    let started = wait_until(|| {
        shared
            .get(&id)
            .map(|item| item.status == Status::Downloading && item.downloaded > 0)
            .unwrap_or(false)
    })
    .await;
    assert!(started, "download never started moving bytes");

    server.shared.pause(&download.id).expect("pause");
    assert!(wait_for(&server.shared, &download.id, Status::Paused).await);
    let paused = server.shared.get(&download.id).unwrap();
    assert!(paused.downloaded > 0);
    assert!(paused.downloaded < data.len() as u64);

    // Lift the limit so the resumed part finishes quickly.
    server.shared.update_settings(&json!({ "speedLimit": 0 }));
    server.shared.resume(&download.id).expect("resume");

    assert!(
        wait_for(&server.shared, &download.id, Status::Completed).await,
        "download did not resume: {:?}",
        server.shared.get(&download.id).map(|item| (item.status, item.error))
    );

    let finished = server.shared.get(&download.id).unwrap();
    assert_eq!(finished.downloaded, data.len() as u64);
    let written = std::fs::read(&finished.file_path).unwrap();
    assert_eq!(written, data, "resumed bytes must match the source exactly");

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn falls_back_to_one_connection_when_ranges_are_ignored() {
    let data = payload(900_000);
    let base = spawn_source(data.clone(), false).await;
    let root = work_dir("single");
    let server = engine(&root).await;
    let target = root.join("out");
    std::fs::create_dir_all(&target).unwrap();

    let download = add_download(&server.shared, format!("{base}/file.bin"), &target, 8, None);

    assert!(
        wait_for(&server.shared, &download.id, Status::Completed).await,
        "download did not complete: {:?}",
        server.shared.get(&download.id).map(|item| (item.status, item.error))
    );

    let finished = server.shared.get(&download.id).unwrap();
    assert!(!finished.resumable);
    assert_eq!(finished.segments.len(), 1);
    assert_eq!(std::fs::read(&finished.file_path).unwrap(), data);

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reports_http_errors_without_crashing() {
    let base = spawn_source(payload(1024), true).await;
    let root = work_dir("missing");
    let server = engine(&root).await;
    let target = root.join("out");
    std::fs::create_dir_all(&target).unwrap();

    let download = add_download(&server.shared, format!("{base}/missing"), &target, 4, None);

    assert!(wait_for(&server.shared, &download.id, Status::Failed).await);
    let failed = server.shared.get(&download.id).unwrap();
    let message = failed.error.unwrap_or_default();
    assert!(
        message.contains("404"),
        "unexpected error message: {message}"
    );

    // The engine must still answer after a failed download.
    let client = authed_client(&root);
    let response = client
        .get(format!("{}/api/state", server.url))
        .send()
        .await
        .expect("engine should still be alive");
    assert!(response.status().is_success());

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rejects_a_checksum_mismatch() {
    let data = payload(600_000);
    let base = spawn_source(data.clone(), true).await;
    let root = work_dir("checksum");
    let server = engine(&root).await;
    let target = root.join("out");
    std::fs::create_dir_all(&target).unwrap();

    let download = add_download(
        &server.shared,
        format!("{base}/file.bin"),
        &target,
        4,
        Some("0".repeat(64)),
    );

    assert!(
        wait_for(&server.shared, &download.id, Status::Failed).await,
        "a wrong checksum must fail the download"
    );
    let failed = server.shared.get(&download.id).unwrap();
    assert_eq!(failed.verified, Some(false));
    assert!(failed
        .error
        .unwrap_or_default()
        .to_lowercase()
        .contains("checksum"));

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_api_serves_state_and_the_embedded_ui() {
    let root = work_dir("api");
    seed_auth_gate(&root, false);
    let server = engine(&root).await;
    let client = authed_client(&root);

    let health = client
        .get(format!("{}/api/health", server.url))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(health["ok"], true);

    let state = client
        .get(format!("{}/api/state", server.url))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert!(state["downloads"].is_array());
    assert!(state["settings"]["downloadDir"].is_string());
    assert!(state["system"]["engine"]
        .as_str()
        .unwrap_or_default()
        .starts_with("Rust engine"));

    let index = client
        .get(format!("{}/", server.url))
        .send()
        .await
        .unwrap();
    assert!(index.status().is_success());
    let html = index.text().await.unwrap();
    assert!(html.contains("<div id=\"root\">"), "the UI should be embedded");

    // A missing asset falls back to the SPA shell, an unknown API path does not.
    let missing_api = client
        .get(format!("{}/api/nope", server.url))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_api.status().as_u16(), 404);

    let _ = std::fs::remove_dir_all(&root);
}

/// A source that refuses unless the cookie the extension would have sent is
/// there — the shape of every logged-in file on the internet.
async fn spawn_locked_source() -> String {
    async fn locked(headers: HeaderMap) -> Response {
        let allowed = headers
            .get(header::COOKIE)
            .and_then(|value| value.to_str().ok())
            .map(|value| value.contains("pass=1"))
            .unwrap_or(false);
        if allowed {
            return Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_LENGTH, 4)
                .body(Body::from(vec![1u8, 2, 3, 4]))
                .unwrap();
        }
        Response::builder()
            .status(StatusCode::FORBIDDEN)
            .body(Body::empty())
            .unwrap()
    }

    let router = Router::new().route("/locked.bin", get(locked));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    format!("http://{address}")
}

/// The probe has to answer "can *this* engine fetch it", not "can an anonymous
/// HEAD reach it" — the extension cancels the browser's copy on the strength of
/// this answer, so a false 403 costs a download and a false 200 costs the file.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_probe_carries_the_session_it_was_given() {
    let root = work_dir("probe");
    let server = engine(&root).await;
    let base = spawn_locked_source().await;
    let client = authed_client(&root);
    let check = format!("{}/api/tools/check", server.url);

    let anonymous = client
        .post(&check)
        .json(&json!({ "url": format!("{base}/locked.bin") }))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(anonymous["ok"], false);
    assert_eq!(anonymous["status"], 403);

    let with_session = client
        .post(&check)
        .json(&json!({
            "url": format!("{base}/locked.bin"),
            "headers": { "Cookie": "pass=1", "Referer": "https://example.com/" }
        }))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(with_session["ok"], true);
    assert_eq!(with_session["status"], 200);
    assert_eq!(with_session["size"], 4);

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn broadcasts_events_to_subscribers() {
    let data = payload(1_500_000);
    let base = spawn_source(data, true).await;
    let root = work_dir("events");
    let server = engine(&root).await;
    let target = root.join("out");
    std::fs::create_dir_all(&target).unwrap();

    // Slow enough that the progress tick fires before the file is done.
    server.shared.update_settings(&json!({ "speedLimit": 1_048_576 }));

    let mut events: broadcast::Receiver<String> = server.shared.events.subscribe();
    let download = add_download(&server.shared, format!("{base}/file.bin"), &target, 4, None);

    let mut saw_completed = false;
    let mut saw_progress = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_secs(5), events.recv()).await {
            Ok(Ok(message)) => {
                if message.contains(&download.id) && message.contains("\"progress\"") {
                    saw_progress = true;
                }
                if message.contains(&download.id) && message.contains("\"completed\"") {
                    saw_completed = true;
                    break;
                }
            }
            _ => break,
        }
    }
    assert!(saw_progress, "expected progress events");
    assert!(saw_completed, "expected a completed event");

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn falls_back_to_a_mirror_when_the_primary_source_is_dead() {
    let data = payload(700_000);
    let dead = spawn_source(payload(10), true).await;
    let good = spawn_source(data.clone(), true).await;
    let root = work_dir("mirror");
    let server = engine(&root).await;
    let target = root.join("out");
    std::fs::create_dir_all(&target).unwrap();

    let download = add_with(
        &server.shared,
        format!("{dead}/gone"),
        vec![format!("{good}/file.bin")],
        &target,
        4,
        None,
        None,
        true,
    );
    assert_eq!(download.urls.len(), 2);

    assert!(
        wait_for(&server.shared, &download.id, Status::Completed).await,
        "the mirror should have rescued the download: {:?}",
        server.shared.get(&download.id).map(|item| (item.status, item.error))
    );
    let finished = server.shared.get(&download.id).unwrap();
    assert_eq!(std::fs::read(&finished.file_path).unwrap(), data);

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn priority_decides_which_queued_download_starts_first() {
    let data = payload(4_000_000);
    let base = spawn_source(data, true).await;
    let root = work_dir("priority");
    let server = engine(&root).await;
    let target = root.join("out");
    std::fs::create_dir_all(&target).unwrap();

    server
        .shared
        .update_settings(&json!({ "maxConcurrent": 1, "speedLimit": 262_144 }));

    let low = add_with(&server.shared, format!("{base}/file.bin"), vec![], &target, 4, Some(2), None, false);
    let high = add_with(&server.shared, format!("{base}/file.bin"), vec![], &target, 4, Some(0), None, false);
    let normal = add_with(&server.shared, format!("{base}/file.bin"), vec![], &target, 4, Some(1), None, false);

    // Duplicate file names are fine: unique_path appends " (1)" and so on.
    server.shared.resume_all();
    tokio::time::sleep(Duration::from_millis(800)).await;

    let high_started = server
        .shared
        .get(&high.id)
        .map(|item| item.status.is_active())
        .unwrap_or(false);
    assert!(high_started, "the high-priority download must run first");
    for other in [&low.id, &normal.id] {
        let status = server.shared.get(other).map(|item| item.status).unwrap();
        assert_eq!(status, Status::Queued, "the queue must hold the rest");
    }

    server.shared.pause_all();
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_per_download_limit_throttles_only_that_download() {
    let data = payload(600_000);
    let base = spawn_source(data.clone(), true).await;
    let root = work_dir("limit");
    let server = engine(&root).await;
    let target = root.join("out");
    std::fs::create_dir_all(&target).unwrap();

    let started = std::time::Instant::now();
    let download = add_with(
        &server.shared,
        format!("{base}/file.bin"),
        vec![],
        &target,
        4,
        None,
        Some(200_000),
        true,
    );

    assert!(wait_for(&server.shared, &download.id, Status::Completed).await);
    let elapsed = started.elapsed();
    assert!(
        elapsed >= Duration::from_millis(1200),
        "600 KB at 200 KB/s should take seconds, took {elapsed:?}"
    );
    assert_eq!(std::fs::read(&server.shared.get(&download.id).unwrap().file_path).unwrap(), data);

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_worker_pool_covers_the_file_exactly_once() {
    let data = payload(6_000_000);
    let base = spawn_source(data.clone(), true).await;
    let root = work_dir("pool");
    let server = engine(&root).await;
    let target = root.join("out");
    std::fs::create_dir_all(&target).unwrap();

    let download = add_download(&server.shared, format!("{base}/file.bin"), &target, 8, None);
    assert!(
        wait_for(&server.shared, &download.id, Status::Completed).await,
        "pool download failed: {:?}",
        server.shared.get(&download.id).map(|item| (item.status, item.error))
    );

    let finished = server.shared.get(&download.id).unwrap();
    assert!(finished.segments.len() > 1);
    let mut bounds: Vec<(u64, u64)> = finished
        .segments
        .iter()
        .map(|segment| (segment.start, segment.end))
        .collect();
    bounds.sort();
    assert_eq!(bounds.first().unwrap().0, 0);
    assert_eq!(bounds.last().unwrap().1, data.len() as u64);
    for pair in bounds.windows(2) {
        assert!(pair[0].1 <= pair[1].0, "segments must not overlap");
    }
    assert_eq!(std::fs::read(&finished.file_path).unwrap(), data);

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mission_control_dna_and_autopilot_follow_a_finished_file() {
    let data = payload(300_000);
    let base = spawn_source(data, true).await;
    let root = work_dir("mission");
    let server = engine(&root).await;
    let shared = server.shared.clone();
    let target = work_dir("mission-out");
    let client = authed_client(&root);

    let record = add_download(
        &shared,
        format!("{base}/file.bin"),
        &target,
        4,
        None,
    );
    assert!(wait_for(&shared, &record.id, Status::Completed).await);
    assert!(wait_until(|| !shared.dna.lock().unwrap().entries.is_empty()).await);

    // One call is enough for the whole Mission Control screen.
    let mission = client
        .get(format!("{}/api/mission", server.url))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(mission["queue"]["completed"], 1);
    assert_eq!(mission["bytes"]["session"], 300_000);
    assert_eq!(mission["dna"]["entries"], 1);
    assert_eq!(mission["automation"]["pipelines"], 0);
    assert!(mission["disk"]["free"].as_u64().unwrap() > 0);
    assert!(mission["alerts"].is_array());

    // File DNA: recorded on finish, hashed on demand, then verified.
    let dna = client
        .get(format!("{}/api/dna", server.url))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    let entry = &dna["entries"][0];
    assert_eq!(entry["fileName"], "file.bin");
    // The host keeps its port here: it is the key the servers panel uses.
    assert_eq!(entry["host"], base.trim_start_matches("http://"));
    assert_eq!(entry["state"], "unknown");
    assert!(entry["sha256"].is_null());

    let verified = client
        .post(format!("{}/api/dna/verify", server.url))
        .json(&json!({ "id": record.id }))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(verified["checked"], 1);
    assert_eq!(verified["entries"][0]["state"], "ok");
    assert_eq!(verified["entries"][0]["sha256"].as_str().unwrap().len(), 64);

    // AutoPilot: save a pipeline, run it by hand, watch the file move.
    let pipeline = json!({
        "id": "p1",
        "name": "File the bins",
        "enabled": true,
        "extensions": ["bin"],
        "hosts": [],
        "minSize": 0,
        "steps": [
            { "kind": "verify", "value": "" },
            { "kind": "rename", "value": "kept-" }
        ]
    });
    let saved = client
        .patch(format!("{}/api/settings", server.url))
        .json(&json!({ "pipelines": [pipeline] }))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(saved["settings"]["pipelines"][0]["name"], "File the bins");

    let listed = client
        .get(format!("{}/api/pipelines", server.url))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(listed["pipelines"].as_array().unwrap().len(), 1);
    assert!(listed["templates"].as_array().unwrap().len() >= 3);

    let ran = client
        .post(format!("{}/api/pipelines/run", server.url))
        .json(&json!({ "pipelineId": "p1", "downloadId": record.id }))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(ran["outcome"], "ok");
    assert!(target.join("kept-file.bin").exists(), "rename should have run");
    assert!(!target.join("file.bin").exists());

    // The record followed the file, so a second verify still says `ok`.
    let moved = shared.get(&record.id).expect("the download is still there");
    assert_eq!(moved.file_name, "kept-file.bin");
    let again = client
        .post(format!("{}/api/dna/verify", server.url))
        .json(&json!({ "id": record.id }))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(again["entries"][0]["state"], "ok");

    let runs = client
        .get(format!("{}/api/pipelines/runs", server.url))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(runs["runs"].as_array().unwrap().len(), 1);
    assert_eq!(runs["runs"][0]["pipelineName"], "File the bins");

    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&target);
}

/// Audit S4: eight characters is forty bits. Without a lifetime and a ceiling on
/// guesses, the pair code was a permanent password to the API token.
#[tokio::test]
async fn a_pair_code_is_single_use_and_guesses_are_capped() {
    let root = work_dir("pairing");
    seed_auth_gate(&root, false);
    let server = engine(&root).await;
    let client = authed_client(&root);

    // Audit S3: the code is not on the wire any more, so the test reads it the way
    // the desktop shell does — in-process.
    let code = server.shared.settings().pairing_code;
    assert_eq!(code.len(), 8, "the engine generated an eight-character code");

    let state: serde_json::Value = client
        .get(format!("{}/api/state", server.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        state["settings"]["pairingCode"].is_null(),
        "the pairing code must not travel over HTTP"
    );
    assert!(
        state["settings"]["apiToken"].is_null(),
        "the API token must not travel over HTTP"
    );
    assert_eq!(state["security"]["pairing"], true);
    assert_eq!(state["security"]["tokenRequired"], false);
    assert!(
        server.shared.settings().pairing_expires_at > 0,
        "the code carries a window from the moment it exists"
    );

    let health: serde_json::Value = client
        .get(format!("{}/api/health", server.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["pairing"], true, "the window is open");
    assert!(
        health["pairingExpiresIn"].as_u64().unwrap_or(0) > 0,
        "health says how long the window has left"
    );

    let wrong = client
        .post(format!("{}/api/pair", server.url))
        .json(&json!({ "code": "ZZZZZZZZ" }))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status().as_u16(), 403, "a wrong code is refused");

    let paired = client
        .post(format!("{}/api/pair", server.url))
        .json(&json!({ "code": code }))
        .send()
        .await
        .unwrap();
    assert_eq!(paired.status().as_u16(), 200);
    let paired: serde_json::Value = paired.json().await.unwrap();
    let token = paired["token"].as_str().unwrap_or_default().to_string();
    assert!(!token.is_empty(), "pairing hands back the token");

    // /api/settings is the other door the credentials used to walk out of.
    let settings: serde_json::Value = client
        .get(format!("{}/api/settings", server.url))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        settings["settings"]["apiToken"].is_null(),
        "the token stays inside the engine, even for a paired caller"
    );
    assert!(settings["settings"]["pairingCode"].is_null());
    assert_eq!(settings["security"]["tokenRequired"], true, "a token is set now");

    // The code that was just spent is replaced, so a second caller holding it —
    // a shoulder-surfer, a screenshot, a log line — learns nothing.
    let after: serde_json::Value = client
        .get(format!("{}/api/state", server.url))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        after["security"]["pairing"], true,
        "a fresh window opens with the new code"
    );
    let rotated = server.shared.settings().pairing_code;
    assert_ne!(rotated, code, "pairing replaces the code");
    assert_eq!(rotated.len(), 8);
    assert!(
        after["settings"]["pairingCode"].is_null(),
        "the rotation is not announced over HTTP either"
    );

    let replay = client
        .post(format!("{}/api/pair", server.url))
        .json(&json!({ "code": code }))
        .send()
        .await
        .unwrap();
    assert_eq!(replay.status().as_u16(), 403, "the spent code is dead");

    let _ = std::fs::remove_dir_all(&root);
}

/// The other half of S4: a machine cannot sit there guessing. Nineteen wrong
/// codes are answered normally (a human mistyping is not an attack); the next
/// one is refused for the rest of the window.
#[tokio::test]
async fn too_many_wrong_pair_codes_are_refused() {
    let root = work_dir("pairing-limit");
    let server = engine(&root).await;
    let client = authed_client(&root);
    let code = server.shared.settings().pairing_code;

    for attempt in 0..20 {
        let response = client
            .post(format!("{}/api/pair", server.url))
            .json(&json!({ "code": "ZZZZZZZZ" }))
            .send()
            .await
            .unwrap();
        assert_eq!(
            response.status().as_u16(),
            403,
            "wrong code #{attempt} is simply wrong"
        );
    }

    // The refusal is about guessing, not about the code: the right code waits too.
    let blocked = client
        .post(format!("{}/api/pair", server.url))
        .json(&json!({ "code": code }))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status().as_u16(), 429, "the window is exhausted");

    let health: serde_json::Value = client
        .get(format!("{}/api/health", server.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["pairing"], true, "the window itself is still open");

    let _ = std::fs::remove_dir_all(&root);
}

/// Prism §M9: a finished file is scanned by an external command, the verdict lands
/// on the row, and nothing is deleted — not even when the scanner says "infected".
#[cfg(unix)]
#[tokio::test]
async fn a_finished_file_is_scanned_and_its_verdict_kept() {
    let root = work_dir("antivirus");
    let server = engine(&root).await;
    let source = spawn_source(payload(200_000), true).await;

    // Stub scanners as real scripts: the same code path a ClamAV or Defender
    // command takes, with no shell quoting hidden inside a settings string.
    let scripts = root.join("scanners");
    std::fs::create_dir_all(&scripts).expect("scanner dir");
    let scanner = |name: &str, body: &str| -> String {
        let path = scripts.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("stub");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        format!("{} {{file}}", path.display())
    };

    server.shared.update_settings(&json!({
        "scanOnComplete": true,
        "scanCommand": scanner("clean.sh", "echo scanned; exit 0"),
    }));

    let record = add_download(&server.shared, format!("{source}/file.bin"), &root, 4, None);
    if !wait_for(&server.shared, &record.id, Status::Completed).await {
        let row = server.shared.get(&record.id).expect("row");
        panic!(
            "the download should finish: {:?} error={:?} {}/{} bytes",
            row.status, row.error, row.downloaded, row.size
        );
    }
    assert!(
        wait_until(|| server.shared.get(&record.id).and_then(|d| d.scan).is_some()).await,
        "the scanner should have run"
    );
    let scanned = server.shared.get(&record.id).expect("row");
    assert_eq!(
        scanned.scan,
        Some(getwort_engine::types::ScanVerdict::Clean),
        "the stub exited 0, so the file is clean"
    );
    assert!(
        std::path::Path::new(&scanned.file_path).is_file(),
        "a clean verdict leaves the file alone"
    );

    // Now a scanner that finds something: exit 1 is ClamAV's "infected".
    server.shared.update_settings(&json!({
        "scanCommand": scanner("bad.sh", "echo FOUND; exit 1"),
    }));
    let second = add_download(&server.shared, format!("{source}/file.bin"), &root, 4, None);
    assert!(wait_for(&server.shared, &second.id, Status::Completed).await);
    assert!(
        wait_until(|| server.shared.get(&second.id).and_then(|d| d.scan).is_some()).await,
        "the scanner should have run"
    );
    let flagged = server.shared.get(&second.id).expect("row");
    match flagged.scan {
        Some(getwort_engine::types::ScanVerdict::Infected { ref detail }) => {
            assert!(detail.contains("FOUND"), "the scanner's words are kept: {detail}");
        }
        other => panic!("expected an infected verdict, got {other:?}"),
    }
    assert!(
        std::path::Path::new(&flagged.file_path).is_file(),
        "an infected verdict must not delete the user's file"
    );
    assert_eq!(
        flagged.status,
        Status::Completed,
        "the download itself stays completed; the verdict is a separate fact"
    );

    // And a scanner that cannot run: an error on the row, the file untouched.
    server.shared.update_settings(&json!({
        "scanCommand": "no-such-scanner-anywhere --scan",
    }));
    let third = add_download(&server.shared, format!("{source}/file.bin"), &root, 4, None);
    assert!(wait_for(&server.shared, &third.id, Status::Completed).await);
    assert!(
        wait_until(|| server.shared.get(&third.id).and_then(|d| d.scan).is_some()).await,
        "the hook should record the failure too"
    );
    let broken = server.shared.get(&third.id).expect("row");
    assert!(
        matches!(broken.scan, Some(getwort_engine::types::ScanVerdict::Error { .. })),
        "a missing scanner is never read as a clean file: {:?}",
        broken.scan
    );
    assert!(std::path::Path::new(&broken.file_path).is_file());

    let _ = std::fs::remove_dir_all(&root);
}

// ------------------------------------- Stage 1 (#34): the split's boundaries

/// The route table is now one function in one file, and this is the test that
/// says the move did not lose a route. Every static path the UI and the
/// extension call must still be registered: a handler that answers "bad
/// request" is fine, a 404 or a 405 means the route vanished with the split.
#[tokio::test]
async fn every_route_in_the_table_is_still_registered() {
    let root = work_dir("routes");
    let server = engine(&root).await;
    let client = authed_client(&root);

    let routes: &[(&str, &str)] = &[
        ("GET", "/api/health"),
        ("GET", "/api/state"),
        ("GET", "/api/system"),
        ("GET", "/api/downloads"),
        ("GET", "/api/downloads/export"),
        ("GET", "/api/stats"),
        ("GET", "/api/stats/daily"),
        ("GET", "/api/logs"),
        ("GET", "/api/history"),
        ("GET", "/api/hosts"),
        ("GET", "/api/hf"),
        ("GET", "/api/video"),
        ("GET", "/api/mission"),
        ("GET", "/api/dna"),
        ("GET", "/api/pipelines"),
        ("GET", "/api/pipelines/runs"),
        ("GET", "/api/native"),
        ("GET", "/api/update"),
        ("GET", "/api/lan"),
        ("GET", "/api/torrent"),
        ("GET", "/api/settings"),
        ("GET", "/api/browse"),
        ("GET", "/api/space"),
        ("POST", "/api/downloads/import"),
        ("POST", "/api/downloads/actions"),
        ("POST", "/api/pair"),
        ("POST", "/api/capture"),
        ("POST", "/api/open"),
        ("POST", "/api/turbo"),
        ("POST", "/api/watchers/check"),
        // The quarantine surface (Issue #56): these routes are exercised
        // end-to-end by tests/quarantine.rs; this table guards against them
        // vanishing from the router.
        ("GET", "/api/quarantine"),
        ("POST", "/api/quarantine/verify"),
        ("POST", "/api/quarantine/restore"),
        ("POST", "/api/quarantine/delete"),
        // The SEC-08 approval surface (Stage 1 security completion): these
        // routes are exercised end-to-end by tests/approvals.rs; this table
        // guards against them vanishing from the router.
        ("GET", "/api/approvals"),
        ("POST", "/api/approvals/route-table-probe/approve"),
        ("POST", "/api/approvals/route-table-probe/deny"),
    ];

    for (method, path) in routes {
        let response = match *method {
            "GET" => client.get(format!("{}{path}", server.url)).send().await,
            _ => client.post(format!("{}{path}", server.url)).send().await,
        }
        .unwrap_or_else(|error| panic!("{method} {path} failed to send: {error}"));
        let status = response.status().as_u16();
        assert_ne!(status, 404, "{method} {path} is no longer routed");
        assert_ne!(status, 405, "{method} {path} lost its method");
    }

    // The control: an unrouted path is still a 404, so the assertion above is
    // not simply "nothing ever returns 404".
    let unknown = client
        .get(format!("{}/api/definitely-not-a-route", server.url))
        .send()
        .await
        .unwrap();
    assert_eq!(unknown.status().as_u16(), 404);

    let _ = std::fs::remove_dir_all(&root);
}

/// The Host/Origin gate is the outermost layer, so it has to refuse before
/// routing, CORS or the token check — including for a route that would have
/// answered 200. This is the HTTP-level twin of the pure decision-table test in
/// `api/guard.rs`.
#[tokio::test]
async fn a_foreign_host_header_never_reaches_a_handler() {
    let root = work_dir("host-gate");
    let server = engine(&root).await;
    let client = authed_client(&root);

    let forged = client
        .get(format!("{}/api/health", server.url))
        .header(header::HOST, "evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(
        forged.status().as_u16(),
        403,
        "a foreign Host header must be refused before routing"
    );
    let body = forged.text().await.unwrap();
    assert!(
        !body.contains("\"ok\""),
        "a refused response carries no handler output: {body}"
    );

    let foreign_origin = client
        .get(format!("{}/api/health", server.url))
        .header(header::ORIGIN, "https://evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(
        foreign_origin.status().as_u16(),
        403,
        "a foreign Origin is refused as well"
    );

    // The same request without either header still works, so the gate is a
    // gate and not a wall.
    let normal = client
        .get(format!("{}/api/health", server.url))
        .send()
        .await
        .unwrap();
    assert_eq!(normal.status().as_u16(), 200);

    let _ = std::fs::remove_dir_all(&root);
}

/// Persistence boundary: the download list the manager holds is written through
/// `Store` and read back by a *second* engine on the same data directory. This
/// is the restart the contract test cannot do, because it has no manager.
#[tokio::test]
async fn the_download_list_survives_a_restart() {
    let root = work_dir("restart");
    let first = engine(&root).await;

    let record = add_with(
        &first.shared,
        "http://127.0.0.1:9/never-fetched.bin".to_string(),
        Vec::new(),
        &root,
        4,
        None,
        None,
        false, // paused: nothing here may touch the network
    );
    assert_eq!(record.status, Status::Paused);
    first.shared.save();

    let second = engine(&root).await;
    let restored = second
        .shared
        .get(&record.id)
        .expect("the paused download is still there after a restart");
    assert_eq!(restored.url, "http://127.0.0.1:9/never-fetched.bin");
    assert_eq!(
        restored.status,
        Status::Paused,
        "a paused download comes back paused, not running"
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// Recoverable state: a `state.json` that cannot be parsed is kept aside and the
/// engine starts empty instead of refusing to start. The unit test proves the
/// store quarantines; this proves the *startup path* uses it.
#[tokio::test]
async fn a_broken_state_file_does_not_stop_the_engine() {
    let root = work_dir("broken-state");
    let data = root.join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("state.json"), b"{ this is not json").unwrap();

    let server = engine(&root).await;
    assert!(server.shared.list().is_empty(), "it starts empty");

    let kept = std::fs::read_dir(&data)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .any(|name| name.starts_with("state.json.broken-"));
    assert!(kept, "the unreadable file is kept, not overwritten");

    let _ = std::fs::remove_dir_all(&root);
}

/// SQLite is not a side quest: the same engine, the same HTTP surface, the same
/// restart — with the rows in a database instead of a JSON file.
#[tokio::test]
async fn the_engine_runs_on_sqlite_and_keeps_its_state() {
    let root = work_dir("sqlite-engine");
    let first = engine_with_store(&root, Some("sqlite")).await;

    let record = add_with(
        &first.shared,
        "http://127.0.0.1:9/sqlite-only.bin".to_string(),
        Vec::new(),
        &root,
        2,
        None,
        None,
        false,
    );
    first.shared.save();

    assert!(
        root.join("data").join("getwort.db").is_file(),
        "the database is where the store said it would be"
    );
    assert!(
        !root.join("data").join("state.json").is_file(),
        "a fresh profile does not also write the JSON file"
    );

    let second = engine_with_store(&root, Some("sqlite")).await;
    let restored = second
        .shared
        .get(&record.id)
        .expect("the download is there after a restart");
    assert_eq!(restored.status, Status::Paused);
    assert_eq!(restored.url, "http://127.0.0.1:9/sqlite-only.bin");

    let _ = std::fs::remove_dir_all(&root);
}

/// A JSON profile written by an older build is imported, and the original file
/// is kept under a name that says what happened to it.
#[tokio::test]
async fn a_json_profile_moves_to_sqlite_without_losing_the_old_file() {
    let root = work_dir("sqlite-import");
    let data = root.join("data");
    std::fs::create_dir_all(&data).unwrap();

    // The JSON build's own writer, so the file is exactly what it would leave.
    let json = getwort_engine::store::JsonStore::new(data.clone());
    let mut settings = getwort_engine::types::Settings::default();
    settings.download_dir = "/tmp/from-json".to_string();
    json.save_state(&settings, &[], 4096).expect("json state");
    drop(json);

    let server = engine_with_store(&root, Some("sqlite")).await;
    assert_eq!(
        server.shared.all_time(),
        4096,
        "the lifetime counter came across"
    );
    assert_eq!(server.shared.settings().download_dir, "/tmp/from-json");

    let archived = std::fs::read_dir(&data)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .any(|name| name.starts_with("state.json.migrated-"));
    assert!(archived, "the JSON file is archived, not deleted");

    let _ = std::fs::remove_dir_all(&root);
}
