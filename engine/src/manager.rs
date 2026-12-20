//! Queue, scheduler, settings and events — the glue around `job`.

use crate::config;
use crate::job;
use crate::ratelimit::SpeedLimiter;
use crate::store;
use crate::types::{Download, Settings, Stats, Status, SystemInfo};
use crate::util::{file_name_from_url, now_ms, sanitize_file_name, unique_path};
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, watch};

pub struct AddInput {
    pub url: String,
    pub dir: Option<String>,
    pub file_name: Option<String>,
    pub connections: Option<u32>,
    pub checksum: Option<String>,
    pub checksum_type: Option<String>,
    pub headers: Option<HashMap<String, String>>,
    pub start: bool,
}

pub struct Shared {
    pub downloads: Mutex<Vec<Download>>,
    pub settings: Mutex<Settings>,
    pub events: broadcast::Sender<String>,
    pub limiter: Arc<SpeedLimiter>,
    pub client: Client,
    pub data_dir: PathBuf,
    pub desktop: bool,
    pub dirty: AtomicBool,
    pub stops: Mutex<HashMap<String, watch::Sender<bool>>>,
    pub jobs: Mutex<HashSet<String>>,
    pub samples: Mutex<HashMap<String, (u64, Instant)>>,
    pub started: Instant,
    pub last_save: Mutex<Instant>,
}

impl Shared {
    // ------------------------------------------------------------- accessors

    pub fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    pub fn get(&self, id: &str) -> Option<Download> {
        self.downloads
            .lock()
            .unwrap()
            .iter()
            .find(|download| download.id == id)
            .cloned()
    }

    pub fn list(&self) -> Vec<Download> {
        let mut items = self.downloads.lock().unwrap().clone();
        items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        items
    }

    pub fn update<F>(&self, id: &str, change: F)
    where
        F: FnOnce(&mut Download),
    {
        let mut items = self.downloads.lock().unwrap();
        if let Some(download) = items.iter_mut().find(|download| download.id == id) {
            change(download);
        }
    }

    pub fn stats(&self) -> Stats {
        let items = self.downloads.lock().unwrap();
        let mut stats = Stats {
            total: items.len() as u64,
            ..Stats::default()
        };
        for download in items.iter() {
            match download.status {
                Status::Probing | Status::Downloading => {
                    stats.active += 1;
                    stats.current_speed += download.speed;
                }
                Status::Queued => stats.queued += 1,
                Status::Completed => stats.completed += 1,
                Status::Failed => stats.failed += 1,
                Status::Paused => stats.paused += 1,
                Status::Canceled => {}
            }
            stats.total_downloaded += if download.status == Status::Completed {
                download.size
            } else {
                download.downloaded
            };
        }
        stats
    }

    pub fn system(&self) -> SystemInfo {
        config::system_info(&self.settings(), &self.data_dir, self.desktop, self.started)
    }

    // ---------------------------------------------------------------- events

    pub fn emit(&self, value: Value) {
        let _ = self.events.send(value.to_string());
    }

    pub fn emit_download(&self, id: &str, reason: &str) {
        if let Some(download) = self.get(id) {
            self.emit(json!({ "type": "download", "download": download, "reason": reason }));
        }
    }

    pub fn toast(&self, message: &str, level: &str) {
        self.emit(json!({ "type": "toast", "level": level, "message": message }));
    }

    // ----------------------------------------------------------- persistence

    pub fn mark_dirty(&self) {
        self.dirty.store(true, Ordering::SeqCst);
    }

    pub fn save(&self) {
        let settings = self.settings();
        let downloads = self.downloads.lock().unwrap().clone();
        store::save(&self.data_dir, &settings, &downloads);
        self.dirty.store(false, Ordering::SeqCst);
        *self.last_save.lock().unwrap() = Instant::now();
    }

    pub fn maybe_save(&self) {
        if !self.dirty.load(Ordering::SeqCst) {
            return;
        }
        let elapsed = self.last_save.lock().unwrap().elapsed();
        if elapsed >= Duration::from_millis(1500) {
            self.save();
        }
    }

    // ------------------------------------------------------------------ add

    pub fn add(self: &Arc<Self>, input: AddInput) -> Result<Download, String> {
        let parsed = reqwest::Url::parse(input.url.trim())
            .map_err(|_| format!("Invalid link: {}", input.url))?;
        if parsed.scheme() != "http" && parsed.scheme() != "https" {
            return Err("Only http:// and https:// links are supported".to_string());
        }
        let url = parsed.to_string();
        let settings = self.settings();
        let dir = input
            .dir
            .clone()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| settings.download_dir.clone());

        let requested = match input.file_name.as_deref() {
            Some(name) if !name.trim().is_empty() => sanitize_file_name(name.trim(), "download"),
            _ => file_name_from_url(&url).unwrap_or_else(|| "download".to_string()),
        };
        let auto_named = input
            .file_name
            .as_deref()
            .map(|name| name.trim().is_empty())
            .unwrap_or(true);
        let (file_name, file_path) = unique_path(&dir, &requested);
        let connections = input
            .connections
            .unwrap_or(settings.connections)
            .clamp(1, 32);

        let record = Download {
            id: uuid::Uuid::new_v4().to_string(),
            url,
            final_url: None,
            file_name,
            dir,
            part_path: format!("{file_path}.getwort.part"),
            file_path,
            size: 0,
            downloaded: 0,
            status: if input.start {
                Status::Queued
            } else {
                Status::Paused
            },
            created_at: now_ms(),
            started_at: None,
            completed_at: None,
            speed: 0.0,
            eta: None,
            connections,
            active_connections: 0,
            resumable: false,
            etag: None,
            last_modified: None,
            content_type: None,
            checksum: input
                .checksum
                .clone()
                .filter(|value| !value.trim().is_empty()),
            checksum_type: input
                .checksum_type
                .clone()
                .filter(|_| input.checksum.is_some()),
            verified: None,
            error: None,
            attempts: 0,
            headers: input.headers.clone(),
            manual_start: Some(!input.start),
            auto_named: Some(auto_named),
            segments: Vec::new(),
        };

        self.downloads.lock().unwrap().push(record.clone());
        self.emit_download(&record.id, "added");
        self.save();
        self.tick();
        Ok(record)
    }

    // ------------------------------------------------------------- controls

    pub fn pause(&self, id: &str) -> Result<Download, String> {
        let mut found = false;
        {
            let mut items = self.downloads.lock().unwrap();
            if let Some(download) = items.iter_mut().find(|download| download.id == id) {
                found = true;
                if download.status == Status::Queued {
                    download.status = Status::Paused;
                }
                download.manual_start = Some(true);
            }
        }
        if !found {
            return Err("Download not found".to_string());
        }
        if let Some(sender) = self.stops.lock().unwrap().get(id) {
            let _ = sender.send(true);
        }
        self.update(id, |download| {
            if download.status.is_active() {
                download.status = Status::Paused;
            }
            download.speed = 0.0;
            download.eta = None;
            download.active_connections = 0;
        });
        self.emit_download(id, "paused");
        self.save();
        self.get(id).ok_or_else(|| "Download not found".to_string())
    }

    pub fn resume(self: &Arc<Self>, id: &str) -> Result<Download, String> {
        {
            let mut items = self.downloads.lock().unwrap();
            let Some(download) = items.iter_mut().find(|download| download.id == id) else {
                return Err("Download not found".to_string());
            };
            if download.status == Status::Completed {
                return Ok(download.clone());
            }
            download.status = Status::Queued;
            download.error = None;
            download.manual_start = Some(false);
        }
        self.emit_download(id, "resumed");
        self.tick();
        self.get(id).ok_or_else(|| "Download not found".to_string())
    }

    pub fn retry(self: &Arc<Self>, id: &str) -> Result<Download, String> {
        {
            let mut items = self.downloads.lock().unwrap();
            let Some(download) = items.iter_mut().find(|download| download.id == id) else {
                return Err("Download not found".to_string());
            };
            download.error = None;
            download.status = Status::Queued;
            download.manual_start = Some(false);
        }
        self.emit_download(id, "retry");
        self.tick();
        self.get(id).ok_or_else(|| "Download not found".to_string())
    }

    pub fn start_now(self: &Arc<Self>, id: &str) -> Result<Download, String> {
        self.resume(id)
    }

    pub fn remove(self: &Arc<Self>, id: &str, delete_file: bool) -> Result<(), String> {
        let removed = {
            let mut items = self.downloads.lock().unwrap();
            match items.iter().position(|download| download.id == id) {
                Some(index) => Some(items.remove(index)),
                None => None,
            }
        };
        let Some(record) = removed else {
            return Err("Download not found".to_string());
        };
        if let Some(sender) = self.stops.lock().unwrap().remove(id) {
            let _ = sender.send(true);
        }
        self.emit(json!({ "type": "removed", "id": id }));
        self.save();

        let shared = self.clone();
        let part_path = record.part_path.clone();
        let file_path = record.file_path.clone();
        let delete_final = delete_file && record.status == Status::Completed;
        tokio::spawn(async move {
            // Give the worker a moment to drop its file handle (Windows).
            tokio::time::sleep(Duration::from_millis(300)).await;
            let _ = std::fs::remove_file(&part_path);
            if delete_final {
                let _ = std::fs::remove_file(&file_path);
            }
            shared.tick();
        });
        Ok(())
    }

    pub fn pause_all(&self) {
        let ids: Vec<String> = {
            let items = self.downloads.lock().unwrap();
            items
                .iter()
                .filter(|download| download.status.is_active() || download.status == Status::Queued)
                .map(|download| download.id.clone())
                .collect()
        };
        for id in ids {
            let _ = self.pause(&id);
        }
    }

    pub fn resume_all(self: &Arc<Self>) {
        let ids: Vec<String> = {
            let mut items = self.downloads.lock().unwrap();
            let mut ids = Vec::new();
            for download in items.iter_mut() {
                if download.status == Status::Paused || download.status == Status::Failed {
                    download.status = Status::Queued;
                    download.error = None;
                    download.manual_start = Some(false);
                    ids.push(download.id.clone());
                }
            }
            ids
        };
        for id in ids {
            self.emit_download(&id, "resumed");
        }
        self.tick();
    }

    pub fn clear_completed(self: &Arc<Self>) {
        let ids: Vec<String> = {
            let items = self.downloads.lock().unwrap();
            items
                .iter()
                .filter(|download| {
                    download.status == Status::Completed || download.status == Status::Canceled
                })
                .map(|download| download.id.clone())
                .collect()
        };
        for id in ids {
            let _ = self.remove(&id, false);
        }
    }

    pub fn open_item(&self, id: &str) -> Result<(), String> {
        let download = self.get(id).ok_or_else(|| "Download not found".to_string())?;
        if download.status == Status::Completed {
            open_external(&download.file_path);
        } else {
            open_external(&download.dir);
        }
        Ok(())
    }

    pub fn reveal_item(&self, id: &str) -> Result<(), String> {
        let download = self.get(id).ok_or_else(|| "Download not found".to_string())?;
        if download.status == Status::Completed {
            reveal_in_folder(&download.file_path);
        } else {
            reveal_in_folder(&download.part_path);
        }
        Ok(())
    }

    // ------------------------------------------------------------- settings

    pub fn update_settings(&self, patch: &Value) -> Settings {
        let mut settings = self.settings();
        if let Some(dir) = patch.get("downloadDir").and_then(|value| value.as_str()) {
            if !dir.trim().is_empty() {
                settings.download_dir = dir.trim().to_string();
            }
        }
        if let Some(value) = patch.get("maxConcurrent").and_then(|value| value.as_u64()) {
            settings.max_concurrent = (value as u32).clamp(1, 20);
        }
        if let Some(value) = patch.get("connections").and_then(|value| value.as_u64()) {
            settings.connections = (value as u32).clamp(1, 32);
        }
        if let Some(value) = patch.get("speedLimit") {
            let limit = value
                .as_u64()
                .or_else(|| value.as_f64().map(|number| number.max(0.0) as u64))
                .unwrap_or(settings.speed_limit);
            settings.speed_limit = limit;
        }
        if let Some(value) = patch.get("autoResume").and_then(|value| value.as_bool()) {
            settings.auto_resume = value;
        }
        if let Some(value) = patch.get("notifyOnComplete").and_then(|value| value.as_bool()) {
            settings.notify_on_complete = value;
        }
        if let Some(value) = patch.get("theme").and_then(|value| value.as_str()) {
            if matches!(value, "dark" | "light" | "system") {
                settings.theme = value.to_string();
            }
        }
        if let Some(value) = patch.get("accent").and_then(|value| value.as_str()) {
            if matches!(value, "violet" | "cyan" | "emerald" | "amber" | "rose" | "blue") {
                settings.accent = value.to_string();
            }
        }

        self.limiter.set_rate(settings.speed_limit);
        *self.settings.lock().unwrap() = settings.clone();
        self.save();
        self.emit(json!({ "type": "settings", "settings": settings }));
        settings
    }

    // ---------------------------------------------------------------- queue

    pub fn tick(self: &Arc<Self>) {
        loop {
            let max_concurrent = self.settings().max_concurrent.max(1) as usize;
            let (active, next) = {
                let items = self.downloads.lock().unwrap();
                let active = items
                    .iter()
                    .filter(|download| download.status.is_active())
                    .count();
                let next = items
                    .iter()
                    .filter(|download| {
                        download.status == Status::Queued && download.manual_start != Some(true)
                    })
                    .min_by_key(|download| download.created_at)
                    .map(|download| download.id.clone());
                (active, next)
            };
            if active >= max_concurrent {
                break;
            }
            let Some(id) = next else {
                break;
            };
            self.start_job(id);
        }
        self.measure_speeds();
        self.maybe_save();
    }

    fn start_job(self: &Arc<Self>, id: String) {
        {
            let mut items = self.downloads.lock().unwrap();
            let Some(record) = items.iter_mut().find(|download| download.id == id) else {
                return;
            };
            if record.status != Status::Queued {
                return;
            }
            record.status = Status::Probing;
            record.error = None;
            record.speed = 0.0;
            record.attempts += 1;
            if record.started_at.is_none() {
                record.started_at = Some(now_ms());
            }
        }

        let (sender, receiver) = watch::channel(false);
        self.stops.lock().unwrap().insert(id.clone(), sender);
        self.jobs.lock().unwrap().insert(id.clone());
        self.emit_download(&id, "started");

        let shared = self.clone();
        tokio::spawn(async move {
            job::run_job(shared.clone(), id.clone(), receiver).await;
            shared.jobs.lock().unwrap().remove(&id);
            shared.stops.lock().unwrap().remove(&id);
            shared.emit_download(&id, "status");
            shared.save();
            shared.tick();
        });
    }

    fn measure_speeds(&self) {
        let now = Instant::now();
        let active: Vec<(String, u64, u64)> = {
            let items = self.downloads.lock().unwrap();
            items
                .iter()
                .filter(|download| download.status.is_active())
                .map(|download| (download.id.clone(), download.downloaded, download.size))
                .collect()
        };

        let mut samples = self.samples.lock().unwrap();
        let mut updates: Vec<(String, f64, Option<f64>)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        for (id, bytes, size) in active {
            seen.insert(id.clone());
            match samples.get(&id).copied() {
                Some((previous, at)) => {
                    let elapsed = now.duration_since(at).as_secs_f64();
                    if elapsed >= 0.2 {
                        let instant = bytes.saturating_sub(previous) as f64 / elapsed;
                        let previous_speed = self
                            .get(&id)
                            .map(|download| download.speed)
                            .unwrap_or(0.0);
                        let speed = if previous_speed <= 0.0 {
                            instant
                        } else {
                            previous_speed * 0.65 + instant * 0.35
                        };
                        let eta = if size > 0 && speed > 1024.0 {
                            Some(size.saturating_sub(bytes) as f64 / speed)
                        } else {
                            None
                        };
                        updates.push((id.clone(), speed, eta));
                        samples.insert(id, (bytes, now));
                    }
                }
                None => {
                    samples.insert(id, (bytes, now));
                }
            }
        }
        samples.retain(|key, _| seen.contains(key));
        drop(samples);

        for (id, speed, eta) in updates {
            self.update(&id, |download| {
                download.speed = speed;
                download.eta = eta;
            });
            self.emit_download(&id, "progress");
        }
    }
}

// ------------------------------------------------------------- OS integration

/// Spawn an opener without ever blocking the engine or panicking when the
/// program is missing (headless Linux boxes have no `xdg-open`).
fn launch(candidates: Vec<(String, Vec<String>)>) {
    std::thread::spawn(move || {
        for (program, args) in candidates {
            match Command::new(&program).args(&args).status() {
                Ok(status) if status.success() => return,
                _ => continue,
            }
        }
    });
}

pub fn open_external(path: &str) {
    #[cfg(target_os = "windows")]
    let candidates = vec![(
        "cmd".to_string(),
        vec!["/c".to_string(), "start".to_string(), "".to_string(), path.to_string()],
    )];
    #[cfg(target_os = "macos")]
    let candidates = vec![("open".to_string(), vec![path.to_string()])];
    #[cfg(all(unix, not(target_os = "macos")))]
    let candidates = vec![
        ("xdg-open".to_string(), vec![path.to_string()]),
        ("gio".to_string(), vec!["open".to_string(), path.to_string()]),
    ];
    launch(candidates);
}

pub fn reveal_in_folder(path: &str) {
    #[cfg(target_os = "windows")]
    let candidates = vec![(
        "explorer.exe".to_string(),
        vec![format!("/select,{path}")],
    )];
    #[cfg(target_os = "macos")]
    let candidates = vec![("open".to_string(), vec!["-R".to_string(), path.to_string()])];
    #[cfg(all(unix, not(target_os = "macos")))]
    let candidates = {
        let folder = std::path::Path::new(path)
            .parent()
            .map(|parent| parent.to_string_lossy().to_string())
            .unwrap_or_else(|| ".".to_string());
        vec![
            ("xdg-open".to_string(), vec![folder.clone()]),
            ("gio".to_string(), vec!["open".to_string(), folder]),
        ]
    };
    launch(candidates);
}
