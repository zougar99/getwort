//! The roll-up the dashboard opens with.
//!
//! One read of the manager, shaped for the UI; no state changes.

use crate::api::prelude::*;

/// Everything the Mission Control screen needs, in one call: the queue, the
/// bytes, the hosts, the disk guard, what is waiting for attention and what the
/// automation layer did last.
pub(crate) async fn mission(State(shared): State<Arc<Shared>>) -> Json<Value> {
    let settings = shared.settings();
    let downloads = shared.downloads.lock().unwrap().clone();
    let mut active = 0usize;
    let mut queued = 0usize;
    let mut paused = 0usize;
    let mut failed = 0usize;
    let mut completed = 0usize;
    let mut speed = 0.0f64;
    for record in &downloads {
        match record.status {
            crate::types::Status::Downloading | crate::types::Status::Probing => active += 1,
            crate::types::Status::Queued => queued += 1,
            crate::types::Status::Paused => paused += 1,
            crate::types::Status::Failed => failed += 1,
            crate::types::Status::Completed => completed += 1,
            crate::types::Status::Canceled => {}
        }
        speed += record.speed;
    }

    let at_now = crate::util::now_ms();
    let (free, total) = crate::config::disk_space(&settings.download_dir);
    let (dna_entries, dna_missing, dna_changed) = shared.dna.lock().unwrap().summary();
    let runs = shared.pilot_runs.lock().unwrap();
    let last_run = runs.front().cloned();
    drop(runs);

    // Everything a person would want to be told, in one list.
    let mut alerts: Vec<Value> = Vec::new();
    for record in downloads.iter().filter(|record| record.status == crate::types::Status::Failed) {
        alerts.push(json!({
            "level": "error",
            "text": format!("{} — {}", record.file_name, record.error.clone().unwrap_or_else(|| "failed".to_string())),
            "downloadId": record.id,
        }));
    }
    for entry in shared.dna.lock().unwrap().entries.iter().take(20) {
        match entry.state {
            crate::dna::DnaState::Missing => alerts.push(json!({
                "level": "warn",
                "text": format!("{} was moved or deleted outside GetWort", entry.file_name),
                "dnaId": entry.id,
            })),
            crate::dna::DnaState::Changed => alerts.push(json!({
                "level": "warn",
                "text": format!("{} changed on disk since it was verified", entry.file_name),
                "dnaId": entry.id,
            })),
            _ => {}
        }
    }
    for host in shared.hosts.list().iter().take(6) {
        if let Some(seconds) = host.parked_seconds {
            if seconds > 0 {
                alerts.push(json!({
                    "level": "warn",
                    "text": format!("{} asked us to wait {}s", host.host, seconds),
                }));
            }
        }
    }
    if free > 0 && free < settings.min_free_disk {
        alerts.push(json!({
            "level": "error",
            "text": format!("Only {} free where downloads go", crate::util::format_bytes(free)),
        }));
    }

    Json(json!({
        "queue": {
            "active": active,
            "queued": queued,
            "paused": paused,
            "failed": failed,
            "completed": completed,
            "total": downloads.len(),
        },
        "speed": { "now": speed, "limit": shared.limiter.rate() },
        "bytes": {
            "session": shared.session_total(),
            "allTime": shared.all_time(),
            "today": shared.finished.lock().unwrap().today(at_now),
        },
        "hosts": shared.hosts.list().into_iter().take(6).collect::<Vec<_>>(),
        "hostsTotal": shared.hosts.list().len(),
        "disk": { "free": free, "total": total, "floor": settings.min_free_disk },
        "dna": { "entries": dna_entries, "missing": dna_missing, "changed": dna_changed },
        "automation": {
            "pipelines": settings.pipelines.len(),
            "enabled": settings.pipelines.iter().filter(|pipeline| pipeline.enabled).count(),
            "lastRun": last_run,
        },
        "alerts": alerts,
        "uptime": shared.started.elapsed().as_secs(),
    }))
}
