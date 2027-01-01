//! GetWort engine — a small, fast download engine in Rust.
//!
//! * multi-connection, resumable HTTP downloads written at absolute offsets
//! * a queue with a concurrency limit and per-download segment plans
//! * a local REST + SSE API (used by the desktop shell and the browser UI)
//! * the built React UI embedded in the binary, so one file serves everything
//!
//! Run it standalone with `cargo run -p getwort-engine` (default port 5178).

pub mod aes;
pub mod antivirus;
pub mod api;
pub mod approval;
pub mod archive;
pub mod config;
pub mod desktop;
pub mod dash;
pub mod dna;
pub mod fsx;
pub mod history;
pub mod hosts;
pub mod inflate;
pub mod job;
pub mod manager;
pub mod secrets;
pub mod native;
pub mod net;
pub mod pilot;
pub mod policy;
pub mod probe;
pub mod quarantine;
pub mod ratelimit;
pub mod single;
pub mod sqlite_store;
pub mod store;
pub mod webhook;
pub mod window_state;
pub mod types;
pub mod video;
pub mod hf;
pub mod localsend;
pub mod torrent;
pub mod mcp;
pub mod mux;
pub mod shelltok;
pub mod util;

use crate::manager::Shared;
use crate::types::{Settings, Status};
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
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
    /// Which `Store` backend to open: `sqlite`, `json`, or `None` for
    /// `GETWORT_STORE` and then the default. Explicit rather than only an
    /// environment variable so a test can pick a backend without racing every
    /// other test in the process through `set_var`.
    pub store: Option<String>,
}

/// Open the configured backend, falling back loudly.
///
/// The one place a concrete `Store` is named (`docs/architecture/STAGE1-STORE.md`).
/// A SQLite database that cannot be opened is not a reason to refuse to start —
/// the user still wants to download — so the JSON store takes over and the log
/// says why. What it must never do is open both and write to both.
fn build_store(data_dir: &Path, choice: Option<&str>) -> Arc<dyn store::Store> {
    let choice = choice
        .map(str::to_string)
        .or_else(|| std::env::var("GETWORT_STORE").ok())
        .unwrap_or_default();
    match choice.trim().to_ascii_lowercase().as_str() {
        "sqlite" | "sqlite3" | "" => match sqlite_store::SqliteStore::open(data_dir) {
            Ok(sqlite) => {
                match sqlite.import_json() {
                    Ok(true) => log::info!("sqlite: the JSON profile was imported"),
                    Ok(false) => {}
                    Err(error) => log::error!("sqlite: the JSON profile could not be imported ({error})"),
                }
                Arc::new(sqlite)
            }
            Err(error) => {
                log::error!("sqlite: {error}; falling back to the JSON store");
                Arc::new(store::JsonStore::new(data_dir.to_path_buf()))
            }
        },
        "json" => Arc::new(store::JsonStore::new(data_dir.to_path_buf())),
        other => {
            log::warn!("unknown GETWORT_STORE={other:?}; using SQLite");
            match sqlite_store::SqliteStore::open(data_dir) {
                Ok(sqlite) => {
                    let _ = sqlite.import_json();
                    Arc::new(sqlite)
                }
                Err(error) => {
                    log::error!("sqlite: {error}; falling back to the JSON store");
                    Arc::new(store::JsonStore::new(data_dir.to_path_buf()))
                }
            }
        }
    }
}

impl Default for StartOptions {
    fn default() -> Self {
        Self {
            port: 5178,
            host: "127.0.0.1".to_string(),
            data_dir: None,
            desktop: false,
            store: None,
        }
    }
}

/// One engine per data directory.
///
/// A second launch used to bind the next free port and run a second copy of the
/// scheduler against the same files. Prism gets this from a Tauri plugin; the
/// part that actually matters needs no dependency at all — an exclusive lock on
/// a file that the process holds for as long as it lives, released by the OS if
/// it dies badly.
pub struct InstanceLock {
    _file: std::fs::File,
}

impl InstanceLock {
    /// `None` means another process already holds this data directory.
    pub fn acquire(data_dir: &std::path::Path) -> Option<InstanceLock> {
        std::fs::create_dir_all(data_dir).ok()?;
        let file = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(data_dir.join("engine.lock"))
            .ok()?;
        match fs2::FileExt::try_lock_exclusive(&file) {
            Ok(()) => Some(InstanceLock { _file: file }),
            Err(_) => None,
        }
    }
}

pub struct RunningServer {
    pub url: String,
    pub addr: SocketAddr,
    pub shared: Arc<Shared>,
}

pub async fn start_server(options: StartOptions) -> anyhow::Result<RunningServer> {
    // The browser integration repairs itself: a manifest that points at an old
    // path, or that lists an id this build no longer uses, is rewritten before
    // anything else happens — but nothing is *created* here; registering the
    // host is the user's decision (A6). It cannot fail the startup.
    for line in native::ensure() {
        log::info!("native host: {line}");
    }

    let data_dir = options.data_dir.clone().unwrap_or_else(config::data_dir);
    // The one place a backend is chosen. Everything below sees `dyn Store`
    // (Stage 1, #34): swapping in SQLite is a line here, not a rewrite of the
    // callers — see `docs/architecture/STAGE1-STORE.md`.
    let store: Arc<dyn store::Store> = build_store(&data_dir, options.store.as_deref());
    let snapshot = match store.load() {
        Ok(snapshot) => snapshot,
        Err(error) => {
            log::error!("state could not be read ({error}); starting from an empty profile");
            store::Snapshot::default()
        }
    };
    let mut settings = snapshot.settings;
    // SEC-06: a Hugging Face token must not live in state.json — migrate it to
    // the backing store (OS credential store on Windows, 0600 secrets file
    // elsewhere) and blank it from the persisted document. One-way, at start.
    let mut secret_migrated = false;
    if !settings.hf_token.trim().is_empty() {
        match crate::secrets::set(crate::secrets::HF_TOKEN, settings.hf_token.trim()) {
            Ok(()) => {
                settings.hf_token.clear();
                secret_migrated = true;
                log::info!("SEC-06: migrated the Hugging Face token out of state.json into the secret store");
            }
            Err(error) => {
                log::warn!(
                    "SEC-06: could not migrate the Hugging Face token into the secret store ({error}); it remains in state.json until a store becomes available"
                );
            }
        }
    }
    // A short code the browser extension can trade for the API token, so the
    // extension never has to guess whether it found *our* engine.
    if settings.pairing_code.trim().is_empty() {
        settings.pairing_code = crate::manager::new_pairing_code();
    }
    // A code from an older build has no window (audit S4: it never expired). Give
    // it one now, so a restart makes it usable for ten minutes and then not — the
    // user can always generate a fresh one under Settings → Browser integration.
    if settings.pairing_expires_at == 0 {
        settings.pairing_expires_at = crate::manager::pairing_window_end(crate::util::now_ms());
    }
    // SEC-01 / P7 (candidate, gated on the compatibility matrix): an install
    // that persisted `authRequired: true` must never come up without a token —
    // mint one at start so "mandatory" is never "locked out". The flip of the
    // persisted default itself stays behind the P7 decision.
    let mut minted_token = false;
    if settings.auth_required && settings.api_token.trim().is_empty() {
        settings.api_token = crate::manager::new_api_token();
        minted_token = true;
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
        finished: Mutex::new(store.load_history()),
        dna: Mutex::new(store.load_dna()),
        pilot_runs: Mutex::new(VecDeque::new()),
        approvals: Mutex::new(crate::approval::ApprovalStore::new()),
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
        pair_attempts: Mutex::new((0, 0)),
        event_tickets: Mutex::new(Vec::new()),
        store,
    });
    if minted_token {
        shared.save();
        log::info!("auth required: minted an API token for an existing install (SEC-01 migration)");
    }
    if secret_migrated {
        shared.save();
    }

    // Servers remember: bring back the per-host limits learned before the last
    // shutdown, each with its own age, so the first run is not throttled twice.
    // Reconcile the OS autostart entry with the saved setting: a user who moved
    // the portable folder, or removed the entry by hand, gets it back. Only the
    // desktop shell does this — `start_server` also backs the CLI and every test,
    // and those must not touch the registry of the machine running them.
    if options.desktop {
        crate::manager::apply_autostart(settings.launch_at_login);
    }

    let remembered = shared.store.load_hosts();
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

#[cfg(test)]
mod instance_lock_tests {
    use super::InstanceLock;

    #[test]
    fn the_second_holder_is_refused_until_the_first_lets_go() {
        let dir = std::env::temp_dir().join(format!(
            "getwort-lock-{}-{}",
            std::process::id(),
            crate::util::now_ms()
        ));
        let first = InstanceLock::acquire(&dir).expect("first instance takes the lock");
        assert!(
            InstanceLock::acquire(&dir).is_none(),
            "a second instance must not take the same data directory"
        );
        drop(first);
        assert!(
            InstanceLock::acquire(&dir).is_some(),
            "the lock is free again once the holder is gone"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
