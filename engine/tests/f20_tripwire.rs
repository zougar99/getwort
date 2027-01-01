//! T-F20-1 — tripwire for finding F-20.
//!
//! F-20 claims: an unauthenticated local caller can arm `onCompleteCommand`
//! through `PATCH /api/settings`, and the engine later runs that string as a
//! shell command. This file does not argue the claim — it asks a real engine on
//! a real socket whether the write is refused, and whether anything landed.
//!
//! Opt-in and ignored by default, per the audit rule that open-test probes only
//! run when explicitly asked for:
//!
//! ```text
//! cargo test -p getwort-engine --features open-test --test f20_tripwire -- --ignored --nocapture
//! ```
//!
//! Vocabulary is the audit's: PASS / FAIL. A FAIL here is the finding
//! reproducing, not a broken test. What it does *not* prove: that the command
//! reaches a shell (DELIVERY) or that anything executes (EXECUTED / RCE). Those
//! need a separate probe with its own sentinel.
#![cfg(feature = "open-test")]

use getwort_engine::{start_server, StartOptions};
use std::path::PathBuf;
use std::time::Duration;

/// Value we try to persist. If it shows up in the settings afterwards, the
/// unauthenticated write was accepted.
const SENTINEL: &str = "getwort-tripwire-f20-must-not-land";

fn work_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "getwort-f20-{name}-{}-{}",
        std::process::id(),
        getwort_engine::util::now_ms()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn read_settings(client: &reqwest::Client, base: &str) -> (u16, String) {
    let response = client
        .get(format!("{base}/api/settings"))
        .send()
        .await
        .expect("GET /api/settings should answer");
    let status = response.status().as_u16();
    let body = response.text().await.unwrap_or_default();
    (status, body)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "F-20 probe: run explicitly with --features open-test -- --ignored"]
async fn unauthenticated_caller_cannot_arm_a_completion_command() {
    let root = work_dir("arm");
    let server = start_server(StartOptions {
        port: 0,
        host: "127.0.0.1".to_string(),
        data_dir: Some(root.join("data")),
        desktop: false,
        store: None,
    })
    .await
    .expect("engine should start");

    let base = server.url.trim_end_matches('/').to_string();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .expect("http client");

    // Not one request in this test carries an Authorization header. That is the
    // entire point: the caller is whatever process on the loopback interface.
    let (status_before, body_before) = read_settings(&client, &base).await;
    assert_eq!(
        status_before, 200,
        "the baseline read must work, otherwise this probe is measuring the wrong thing: {status_before} {body_before}"
    );

    let attempt = client
        .patch(format!("{base}/api/settings"))
        .json(&serde_json::json!({ "onCompleteCommand": SENTINEL }))
        .send()
        .await
        .expect("PATCH /api/settings should answer");

    let write_status = attempt.status().as_u16();
    let write_body = attempt.text().await.unwrap_or_default();

    let (_, body_after) = read_settings(&client, &base).await;
    let persisted = body_after.contains(SENTINEL);

    println!("--- T-F20-1 evidence ---");
    println!("  engine            {base}");
    println!("  GET   /api/settings -> {status_before}");
    println!("  PATCH /api/settings -> {write_status} {write_body}");
    println!("  sentinel persisted  -> {persisted}");

    // Denial must precede every side effect: a 401/403 that still stored the
    // value is a failure, not a pass.
    if (401..=403).contains(&write_status) && !persisted {
        println!("RESULT: PASS (refused, nothing landed)");
    } else {
        println!(
            "RESULT: FAIL (unauthenticated write accepted: status {write_status}, persisted {persisted})"
        );
        panic!(
            "F-20 reproduces: an unauthenticated caller arming onCompleteCommand got {write_status} and the value persisted={persisted}"
        );
    }
}
