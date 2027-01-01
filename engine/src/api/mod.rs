//! Local REST API + the embedded React UI.
//!
//! Stage 1 (#34) split this file by responsibility; the plan and the contract are
//! written in `docs/architecture/STAGE1-STORE.md`. What is left here is the part
//! that is genuinely a table of contents:
//!
//! - `prelude` — the shared vocabulary every other module assumes;
//! - `guard` — who a request is addressed to, and which origins may read it;
//! - `auth` — the optional bearer token, redaction and the security summary;
//! - `pairing` — one browser hands its token to one engine;
//! - `handlers/` — one file per feature, each owning the state it reads;
//! - `static_files` — the UI, compiled into the binary;
//! - `router` — the only place that names a handler, so a route table can be read
//!   in one screen (`mod.rs` is now a router, not a program).
//!
//! The rule the split follows: a module owns the state it reads and the errors it
//! returns, and `mod.rs` only wires them together.

mod auth;
mod error;
mod guard;
mod handlers;
pub(crate) mod pairing;
mod prelude;
mod static_files;

#[cfg(test)]
mod tests;

pub use error::ApiError;
pub use static_files::WEB;

use auth::require_token;
use guard::{allow_extensions, require_local_authority};
use handlers::*;
use pairing::pair;
use prelude::*;
use static_files::static_file;

/// The whole HTTP surface. Everything the app can do over HTTP is named here —
/// no route is registered anywhere else, so a security review of the API can
/// read this one function and the layers below it.
pub fn router(shared: Arc<Shared>) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/pair", post(pair))
        .route("/api/events/ticket", post(events_ticket))
        .route("/api/state", get(state))
        .route("/api/system", get(system))
        .route("/api/downloads", get(list_downloads).post(create_download))
        .route("/api/downloads/actions", post(bulk_action))
        .route("/api/downloads/export", get(export_downloads))
        .route("/api/downloads/import", post(import_downloads))
        .route("/api/stats", get(stats))
        .route("/api/logs", get(logs))
        .route("/api/history", get(list_history).delete(clear_history))
        .route("/api/stats/daily", get(daily_stats))
        .route("/api/webhook/test", post(test_webhook))
        .route("/api/hosts", get(list_hosts))
        .route("/api/hosts/forget", post(forget_host))
        .route("/api/hf", get(hf_files))
        .route("/api/hf/add", post(hf_add))
        .route("/api/video", get(video_probe))
        .route("/api/video/add", post(video_add))
        .route("/api/mission", get(mission))
        .route("/api/dna", get(list_dna))
        .route("/api/dna/verify", post(verify_dna))
        .route("/api/pipelines", get(list_pipelines))
        .route("/api/pipelines/run", post(run_pipeline))
        .route("/api/pipelines/runs", get(list_runs))
        .route("/api/quarantine", get(list_quarantine).post(quarantine_download))
        .route("/api/quarantine/verify", post(verify_quarantine))
        .route("/api/quarantine/restore", post(restore_quarantine))
        .route("/api/quarantine/delete", post(delete_quarantine))
        .route("/api/approvals", get(list_approvals))
        .route("/api/approvals/:id/approve", post(approve_approval))
        .route("/api/approvals/:id/deny", post(deny_approval))
        .route("/api/native", get(native_status))
        .route("/api/native/install", post(native_install))
        .route("/api/native/repair", post(native_repair))
        .route("/api/native/uninstall", post(native_uninstall))
        .route("/api/update", get(check_update))
        .route("/api/tools/hash", post(tool_hash))
        .route("/api/tools/mux", post(tool_mux))
        .route("/api/lan", get(lan_status))
        .route("/api/lan/start", post(lan_start))
        .route("/api/lan/stop", post(lan_stop))
        .route("/api/lan/send", post(lan_send))
        .route("/api/torrent", get(torrent_status).post(torrent_start).delete(torrent_stop))
        .route("/api/tools/check", post(tool_check))
        .route("/api/tools/cleanup", post(tool_cleanup))
        .route("/api/turbo", post(set_turbo))
        .route("/api/watchers/check", post(check_watchers))
        .route("/api/downloads/:id", get(get_download).delete(delete_download))
        .route("/api/downloads/:id/action", post(download_action))
        .route("/api/downloads/:id/target", post(set_download_target))
        // "Click a link": create it paused and hand back everything a save
        // dialog needs (real size, range support, MIME, free space).
        .route("/api/capture", post(capture_download))
        .route("/api/settings", get(get_settings).patch(patch_settings))
        .route("/api/browse", get(browse))
        .route("/api/space", get(folder_space))
        .route("/api/open", post(open_path))
        .route("/api/events", get(events))
        .fallback(get(static_file))
        .with_state(shared.clone())
        // Optional bearer token (Settings → Security). Off by default; when it
        // is on, `/api/health` and the static UI stay reachable.
        .layer(axum::middleware::from_fn_with_state(
            shared.clone(),
            require_token,
        ))
        // Browser-extension origins only: a normal web page still cannot poke
        // the API.
        .layer(axum::middleware::from_fn(allow_extensions))
        // Added last on purpose: the last `.layer()` is the outermost one, so
        // this runs before any routing, any CORS and any token check. A request
        // addressed to somebody else's hostname never reaches a handler.
        .layer(axum::middleware::from_fn_with_state(
            shared.clone(),
            require_local_authority,
        ))
}
