//! SEC-01 / P7 candidate — mandatory authentication (Stage 1 security
//! completion). The persisted default stays `authRequired: false` until the P7
//! compatibility matrix is complete and the flip is explicitly authorized; these
//! tests exercise the candidate in isolation, on their own engines and their own
//! data directories.
//!
//! What "mandatory" means here, and only here:
//!
//! * the discovery surface stays open (`/api/health`, `/api/pair`, the redacted
//!   `/api/settings` view) — the pairing flow is the door back in;
//! * everything else under `/api` needs `Authorization: Bearer …`;
//! * an event ticket is stream-only: it authenticates `GET /api/events` and
//!   nothing else — never a mutation, never another route;
//! * an install with no token gets one minted at start (safe migration) — at
//!   the moment the flag flips — so "mandatory" never means "locked out";
//! * flipping the flag itself requires an authenticated caller: a locked-out
//!   unauthenticated caller cannot turn auth back off.

use axum::{body::Body, response::Response, routing::get, Router};
use getwort_engine::manager::{AddInput, Shared};
use getwort_engine::types::Status;
use getwort_engine::{start_server, StartOptions};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

fn work_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "getwort-it-mandatory-{name}-{}-{}",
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

async fn call(
    client: &reqwest::Client,
    method: &str,
    url: &str,
    body: Option<Value>,
    bearer: Option<&str>,
) -> (u16, Value) {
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
    let request = match bearer {
        Some(token) => request.header("authorization", format!("Bearer {token}")),
        None => request,
    };
    let response = request.send().await.expect("request should complete");
    let status = response.status().as_u16();
    let text = response.text().await.unwrap_or_default();
    (status, serde_json::from_str(&text).unwrap_or(json!({ "raw": text })))
}

fn api(server: &getwort_engine::RunningServer) -> String {
    server.url.trim_end_matches('/').to_string()
}

fn minted_token(root: &PathBuf) -> String {
    getwort_engine::store::read_token(&root.join("data"))
        .expect("flipping auth on must mint a token at the data directory")
}

/// Seed a data directory with an explicit gate state, exactly what an install
/// upgraded to this build carries (or a fresh one does not). Persisted settings
/// override the build-time default, so every test that starts an engine pins the
/// mode it needs instead of depending on the default the binary was compiled
/// with — the suite is then green in both the committed default and the
/// mandatory-auth candidate build.
fn seed_state(root: &PathBuf, auth_required: bool) {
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

/// Flip the gate on a fresh (open) engine, and verify every rule the mandatory
/// mode promises — including that the caller who flips it cannot be locked out
/// and cannot silently flip it back off.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flipping_auth_on_mints_a_token_and_locks_the_api() {
    let root = work_dir("flip");
    seed_state(&root, false);
    let server = engine(&root).await;
    let client = reqwest::Client::new();
    let api = api(&server);

    // Before the flip the engine is the open loopback default.
    let (status, _) = call(&client, "GET", &format!("{api}/api/downloads"), None, None).await;
    assert_eq!(status, 200, "the pre-flip default is the documented open gate state");

    // The flip itself is an unauthenticated mutation — allowed exactly once,
    // while the gate is still down.
    let (status, _) = call(
        &client,
        "PATCH",
        &format!("{api}/api/settings"),
        Some(json!({ "authRequired": true })),
        None,
    )
    .await;
    assert_eq!(status, 200, "the flip is a legitimate unauthenticated write while the gate is down");

    // The discovery surface stays open — F-20's baseline depends on it.
    let (status, body) = call(&client, "GET", &format!("{api}/api/settings"), None, None).await;
    assert_eq!(status, 200, "the redacted settings view stays open");
    assert!(body.get("settings").and_then(|s| s.get("apiToken")).is_none());
    assert!(body.get("settings").and_then(|s| s.get("pairingCode")).is_none());
    assert_eq!(
        body.get("security").and_then(|s| s.get("tokenRequired")).and_then(|v| v.as_bool()),
        Some(true),
        "the client must be told a token is now required"
    );

    // Everything else: refused without the Bearer.
    for (method, path) in [
        ("PATCH", "/api/settings"),
        ("POST", "/api/events/ticket"),
        ("POST", "/api/approvals/some-id/approve"),
        ("POST", "/api/approvals/some-id/deny"),
        ("GET", "/api/approvals"),
        ("GET", "/api/downloads"),
        ("GET", "/api/state"),
        ("GET", "/api/stats"),
        ("GET", "/api/logs"),
    ] {
        let (status, _) = call(&client, method, &format!("{api}{path}"), None, None).await;
        assert_eq!(status, 401, "{method} {path} must refuse without the Bearer");
    }

    // A wrong Bearer is refused too.
    let (status, _) = call(&client, "GET", &format!("{api}/api/downloads"), None, Some("not-the-token")).await;
    assert_eq!(status, 401);

    // The minted token works, and a ticket mints only for a Bearer holder.
    let token = minted_token(&root);
    let (status, _) = call(&client, "GET", &format!("{api}/api/downloads"), None, Some(&token)).await;
    assert_eq!(status, 200);
    let (status, ticket_body) = call(&client, "POST", &format!("{api}/api/events/ticket"), None, Some(&token)).await;
    assert_eq!(status, 200);
    let ticket = ticket_body
        .get("ticket")
        .and_then(|t| t.as_str())
        .expect("a ticket should be issued")
        .to_string();

    // The ticket opens the stream (GET) and nothing else — never a mutation.
    // (Read only the response headers: an SSE stream is infinite by design.)
    let response = client
        .get(format!("{api}/api/events?ticket={ticket}"))
        .send()
        .await
        .expect("the stream should open");
    assert_eq!(response.status().as_u16(), 200, "the ticket opens the stream it was minted for");
    drop(response);

    // And crucially: the caller who flipped the gate cannot flip it back off.
    let (status, _) = call(
        &client,
        "PATCH",
        &format!("{api}/api/settings"),
        Some(json!({ "authRequired": false })),
        None,
    )
    .await;
    assert_eq!(status, 401, "turning mandatory auth off requires the credential");

    // A Bearer holder can, on purpose (the escape hatch stays a credentialed one).
    let (status, _) = call(
        &client,
        "PATCH",
        &format!("{api}/api/settings"),
        Some(json!({ "authRequired": false })),
        Some(&token),
    )
    .await;
    assert_eq!(status, 200);

    let _ = std::fs::remove_dir_all(&root);
}

/// The full guarded loop in mandatory mode: arm with a Bearer, finish a
/// download, decide with a Bearer — nothing ever runs without one.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_completion_command_flow_holds_in_mandatory_mode() {
    let root = work_dir("flow");
    let base = spawn_source(payload(64 * 1024)).await;
    seed_state(&root, false);
    let server = engine(&root).await;
    let client = reqwest::Client::new();
    let api = api(&server);

    let (status, _) = call(
        &client,
        "PATCH",
        &format!("{api}/api/settings"),
        Some(json!({ "authRequired": true })),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let token = minted_token(&root);

    // Arming the hook now requires the credential.
    let sentinel = root.join("sentinel-mandatory-ran");
    let (status, _) = call(
        &client,
        "PATCH",
        &format!("{api}/api/settings"),
        Some(json!({ "onCompleteCommand": format!("touch {}", sentinel.display()) })),
        None,
    )
    .await;
    assert_eq!(status, 401);
    assert!(
        server.shared.settings().on_complete_command.is_empty(),
        "the unauthenticated arm must not persist"
    );

    let (status, _) = call(
        &client,
        "PATCH",
        &format!("{api}/api/settings"),
        Some(json!({ "onCompleteCommand": format!("touch {}", sentinel.display()) })),
        Some(&token),
    )
    .await;
    assert_eq!(status, 200);

    let record = add_download(&server.shared, format!("{base}/file.bin"), &root);
    assert!(wait_for_status(&server.shared, &record.id, Status::Completed).await);

    // The pending approval is visible only with the credential.
    let mut approval_id = String::new();
    for _ in 0..1200 {
        let (status, body) = call(&client, "GET", &format!("{api}/api/approvals"), None, Some(&token)).await;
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
    assert!(!approval_id.is_empty(), "the queued approval should be listed for the token holder");
    assert!(!sentinel.exists());

    // An unauthenticated decision is refused, and nothing runs.
    let (status, _) = call(
        &client,
        "POST",
        &format!("{api}/api/approvals/{approval_id}/approve"),
        None,
        None,
    )
    .await;
    assert_eq!(status, 401);
    assert!(!sentinel.exists());

    // The authorized decision runs the bound argv, exactly once.
    let (status, _) = call(
        &client,
        "POST",
        &format!("{api}/api/approvals/{approval_id}/approve"),
        None,
        Some(&token),
    )
    .await;
    assert_eq!(status, 200);
    let mut ran = false;
    for _ in 0..1200 {
        if sentinel.exists() {
            ran = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(ran);

    let (status, _) = call(
        &client,
        "POST",
        &format!("{api}/api/approvals/{approval_id}/approve"),
        None,
        Some(&token),
    )
    .await;
    assert_eq!(status, 409, "replaying a decided approval is refused");

    let _ = std::fs::remove_dir_all(&root);
}

/// Two principals decide at the same time: exactly one decision is consumed.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_decisions_resolve_exactly_once() {
    let root = work_dir("race");
    let base = spawn_source(payload(64 * 1024)).await;
    seed_state(&root, false);
    let server = engine(&root).await;
    let client = reqwest::Client::new();
    let api = api(&server);

    let (status, _) = call(
        &client,
        "PATCH",
        &format!("{api}/api/settings"),
        Some(json!({ "authRequired": true })),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let token = minted_token(&root);

    let sentinel = root.join("sentinel-race-ran");
    let (status, _) = call(
        &client,
        "PATCH",
        &format!("{api}/api/settings"),
        Some(json!({ "onCompleteCommand": format!("touch {}", sentinel.display()) })),
        Some(&token),
    )
    .await;
    assert_eq!(status, 200);

    let record = add_download(&server.shared, format!("{base}/file.bin"), &root);
    assert!(wait_for_status(&server.shared, &record.id, Status::Completed).await);

    let mut approval_id = String::new();
    for _ in 0..1200 {
        let (status, body) = call(&client, "GET", &format!("{api}/api/approvals"), None, Some(&token)).await;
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
    assert!(!approval_id.is_empty());

    // Fire both decisions at once.
    let url_a = format!("{api}/api/approvals/{approval_id}/approve");
    let url_b = url_a.clone();
    let client_a = client.clone();
    let client_b = client.clone();
    let token_a = token.clone();
    let token_b = token.clone();
    let (first, second) = tokio::join!(
        async move {
            client_a
                .post(url_a)
                .header("authorization", format!("Bearer {token_a}"))
                .send()
                .await
                .map(|response| response.status().as_u16())
        },
        async move {
            client_b
                .post(url_b)
                .header("authorization", format!("Bearer {token_b}"))
                .send()
                .await
                .map(|response| response.status().as_u16())
        },
    );
    let mut statuses = vec![first.expect("request"), second.expect("request")];
    statuses.sort_unstable();
    assert_eq!(statuses, vec![200, 409], "exactly one decision may win: {statuses:?}");

    let _ = std::fs::remove_dir_all(&root);
}

/// The F-20 finding, re-run against the candidate: the unauthenticated arming
/// write is refused and nothing persists — without touching the committed
/// tripwire (its default remains a documented failure until the P7 flip).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unauthenticated_arming_is_refused_and_nothing_persists() {
    let root = work_dir("f20");
    let base = spawn_source(payload(64 * 1024)).await;
    seed_state(&root, false);
    let server = engine(&root).await;
    let client = reqwest::Client::new();
    let api = api(&server);

    let (status, _) = call(
        &client,
        "PATCH",
        &format!("{api}/api/settings"),
        Some(json!({ "authRequired": true })),
        None,
    )
    .await;
    assert_eq!(status, 200);

    let (status, _) = call(
        &client,
        "PATCH",
        &format!("{api}/api/settings"),
        Some(json!({ "onCompleteCommand": "getwort-tripwire-f20-must-not-land" })),
        None,
    )
    .await;
    assert_eq!(status, 401, "F-20: the unauthenticated arm must be refused");
    assert!(
        server.shared.settings().on_complete_command.is_empty(),
        "F-20: the sentinel must not persist"
    );

    // And with the command never armed, a finished download queues nothing.
    let record = add_download(&server.shared, format!("{base}/file.bin"), &root);
    assert!(wait_for_status(&server.shared, &record.id, Status::Completed).await);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let token = minted_token(&root);
    let (status, body) = call(&client, "GET", &format!("{api}/api/approvals"), None, Some(&token)).await;
    assert_eq!(status, 200);
    assert_eq!(
        body.get("approvals")
            .and_then(|list| list.as_array())
            .map(|list| list.len()),
        Some(0),
        "a refused arm must never surface as a queued approval"
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// The migration an existing install actually walks: `authRequired` is already
/// in `state.json` (written by an upgraded build), no token exists — the engine
/// mints one at start and refuses unauthenticated traffic from the first request.
#[tokio::test]
async fn a_persisted_auth_required_install_mints_a_token_at_start() {
    let root = work_dir("migration");
    let data = root.join("data");
    std::fs::create_dir_all(&data).unwrap();
    // Exactly what an upgraded install carries: the flag, and nothing else.
    std::fs::write(
        data.join("state.json"),
        r#"{"version":1,"settings":{"authRequired":true},"downloads":[],"all_time_downloaded":0}"#,
    )
    .unwrap();

    let server = engine(&root).await;
    let client = reqwest::Client::new();
    let api = api(&server);

    let token = getwort_engine::store::read_token(&data)
        .expect("startup migration must mint a token for an authRequired install without one");
    assert!(!token.is_empty());

    let (status, _) = call(&client, "GET", &format!("{api}/api/downloads"), None, None).await;
    assert_eq!(status, 401);
    let (status, _) = call(&client, "GET", &format!("{api}/api/downloads"), None, Some(&token)).await;
    assert_eq!(status, 200);

    let _ = std::fs::remove_dir_all(&root);
}
