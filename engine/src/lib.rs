//! GetWort engine — a small, fast download engine in Rust.
//!
//! * multi-connection, resumable HTTP downloads written at absolute offsets
//! * a queue with a concurrency limit and per-download segment plans
//! * a local REST + SSE API (used by the desktop shell and the browser UI)
//! * the built React UI embedded in the binary, so one file serves everything
//!
//! Run it standalone with `cargo run -p getwort-engine` (default port 5178).

pub mod aes;
pub mod api;
pub mod config;
pub mod dash;
pub mod dna;
pub mod history;
pub mod hosts;
pub mod job;
pub mod manager;
pub mod native;
pub mod net;
pub mod pilot;
pub mod probe;
pub mod ratelimit;
pub mod store;
pub mod webhook;
pub mod types;
pub mod video;
pub mod hf;
pub mod mcp;
pub mod util;

use crate::manager::Shared;
use crate::types::{Settings, Status};
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

#[derive(Clone, Debug)]
pub struct StartOptions {
    pub port: u16,
    pub host: String,
    pub data_dir: Option<PathBuf>,
    pub desktop: bool,
}

impl Default for StartOptions {
    fn default() -> Self {
        Self {
            port: 5178,
            host: "127.0.0.1".to_string(),
            data_dir: None,
            desktop: false,
        }
    }
}

pub struct RunningServer {
    pub url: String,
    pub addr: SocketAddr,
    pub shared: Arc<Shared>,
}

pub async fn start_server(options: StartOptions) -> anyhow::Result<RunningServer> {
    let data_dir = options.data_dir.clone().unwrap_or_else(config::data_dir);
    let snapshot = store::load(&data_dir);
    let mut settings = snapshot.settings;
    // A short code the browser extension can trade for the API token, so the
    // extension never has to guess whether it found *our* engine.
    if settings.pairing_code.trim().is_empty() {
        settings.pairing_code = crate::manager::new_pairing_code();
    }
    let mut downloads = snapshot.downloads;
    let all_time = snapshot.all_time_downloaded;

    // Anything that was still running when we quit is resumed (or paused).
    for record in downloads.iter_mut() {
        if record.status.is_active() || record.status == Status::Queued {
            record.status = if settings.auto_resume {
                Status::Queued
            } else {
                Status::Paused
            };
        }
        record.speed = 0.0;
        record.active_connections = 0;
        record.eta = None;
    }

    let (events, _) = broadcast::channel::<String>(512);
    let limiter = Arc::new(ratelimit::SpeedLimiter::new(settings.speed_limit));
    let client = net::build_client(&settings.user_agent, &settings.proxy);

    let shared = Arc::new(Shared {
        downloads: Mutex::new(downloads),
        settings: Mutex::new(settings.clone()),
        events,
        limiter,
        client: RwLock::new(client),
        all_time: AtomicU64::new(all_time),
        session: AtomicU64::new(0),
        history: Mutex::new(Vec::new()),
        logs: Mutex::new(VecDeque::new()),
        turbo_until: AtomicU64::new(0),
        slow_since: Mutex::new(HashMap::new()),
        disk_ok: AtomicU64::new(1),
        disk_checked_at: AtomicU64::new(0),
        disk_warned_at: AtomicU64::new(0),
        peaks: Mutex::new(HashMap::new()),
        watchers_checked_at: AtomicU64::new(0),
        hosts: crate::hosts::HostLimits::new(settings.max_per_host),
        finished: Mutex::new(crate::history::load(&data_dir)),
        dna: Mutex::new(crate::dna::load(&data_dir)),
        pilot_runs: Mutex::new(VecDeque::new()),
        inbox_checked_at: AtomicU64::new(0),
        data_dir: data_dir.clone(),
        desktop: options.desktop,
        dirty: AtomicBool::new(false),
        stops: Mutex::new(HashMap::new()),
        jobs: Mutex::new(HashSet::new()),
        samples: Mutex::new(HashMap::new()),
        claims: Mutex::new(HashMap::new()),
        limiters: Mutex::new(HashMap::new()),
        started: Instant::now(),
        last_save: Mutex::new(Instant::now()),
        remembered: Mutex::new(String::new()),
    });

    // Servers remember: bring back the per-host limits learned before the last
    // shutdown, each with its own age, so the first run is not throttled twice.
    // Reconcile the OS autostart entry with the saved setting: a user who moved
    // the portable folder, or removed the entry by hand, gets it back. Only the
    // desktop shell does this — `start_server` also backs the CLI and every test,
    // and those must not touch the registry of the machine running them.
    if options.desktop {
        crate::manager::apply_autostart(settings.launch_at_login);
    }

    let remembered = crate::hosts::load_remembered(&data_dir);
    if !remembered.is_empty() {
        let mut restored = 0;
        for (host, limit, age) in &remembered {
            if shared.hosts.restore(host, *limit, *age) {
                restored += 1;
            }
        }
        // Anything already written to disk is not new.
        {
            let mut written = shared.remembered.lock().unwrap();
            *written = shared
                .hosts
                .learned()
                .iter()
                .map(|(host, limit)| format!("{host}={limit}"))
                .collect::<Vec<_>>()
                .join("\n");
        }
        if restored > 0 {
            shared.log(
                "info",
                format!(
                    "remembered per-host limits for {restored} server{}",
                    if restored == 1 { "" } else { "s" }
                ),
            );
        }
    }

    let app = api::router(shared.clone());
    // LAN mode: the engine listens on every interface, not just loopback.
    let host = if shared.settings().allow_lan && options.host == "127.0.0.1" {
        "0.0.0.0".to_string()
    } else {
        options.host.clone()
    };
    let address = format!("{}:{}", host, options.port);
    let listener = tokio::net::TcpListener::bind(address.as_str()).await?;
    let addr = listener.local_addr()?;

    // A fixed name for a moving port: anything that needs to find this engine
    // (the native messaging host first) reads one file instead of guessing a
    // window of ports. Stale files are harmless — the reader proves the port
    // answers and falls back to the scan when it does not.
    let ipc = serde_json::json!({
        "app": "getwort",
        "port": addr.port(),
        "pid": std::process::id(),
        "version": env!("CARGO_PKG_VERSION"),
        "tokenRequired": !shared.settings().api_token.trim().is_empty(),
    });
    let _ = std::fs::create_dir_all(&data_dir);
    let _ = std::fs::write(data_dir.join("ipc.json"), ipc.to_string());

    tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, app).await {
            eprintln!("[getwort] server stopped: {error}");
        }
    });

    // Scheduler: starts queued downloads, updates speeds, flushes state.
    let scheduler = shared.clone();
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_millis(400));
        loop {
            ticker.tick().await;
            scheduler.tick();
        }
    });

    Ok(RunningServer {
        url: format!("http://127.0.0.1:{}", addr.port()),
        addr,
        shared,
    })
}

/// Settings with defaults applied for the current machine (used by tests).
pub fn default_settings() -> Settings {
    Settings::default()
}
