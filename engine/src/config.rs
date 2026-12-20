//! Paths, defaults and system information.

use crate::types::{Settings, SystemInfo};
use std::path::{Path, PathBuf};
use std::time::Instant;

pub fn data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("GETWORT_DATA_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("GetWort")
}

pub fn default_download_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("GETWORT_DOWNLOAD_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    let base = dirs::download_dir()
        .or_else(|| dirs::home_dir().map(|home| home.join("Downloads")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("GetWort")
}

pub fn default_download_dir_string() -> String {
    default_download_dir().to_string_lossy().to_string()
}

/// Free/total space of the filesystem that holds `dir` (walking up while the
/// folder does not exist yet).
pub fn disk_space(dir: &str) -> (u64, u64) {
    let mut candidate = PathBuf::from(dir);
    if candidate.as_os_str().is_empty() {
        candidate = PathBuf::from(".");
    }
    for _ in 0..8 {
        if let Ok(free) = fs2::available_space(&candidate) {
            let total = fs2::total_space(&candidate).unwrap_or(0);
            return (free, total);
        }
        match candidate.parent() {
            Some(parent) if parent != candidate.as_path() => candidate = parent.to_path_buf(),
            _ => break,
        }
    }
    (0, 0)
}

pub fn hostname() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .or_else(|_| std::env::var("NAME"))
        .unwrap_or_else(|_| "localhost".to_string())
}

pub fn system_info(settings: &Settings, data_dir: &Path, desktop: bool, started: Instant) -> SystemInfo {
    let (free_disk, total_disk) = disk_space(&settings.download_dir);
    SystemInfo {
        platform: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        hostname: hostname(),
        cpu_count: std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1),
        total_memory: 0,
        free_memory: 0,
        data_dir: data_dir.to_string_lossy().to_string(),
        download_dir: settings.download_dir.clone(),
        free_disk,
        total_disk,
        engine: format!("Rust engine {}", env!("CARGO_PKG_VERSION")),
        version: env!("CARGO_PKG_VERSION").to_string(),
        desktop,
        uptime: started.elapsed().as_secs(),
        state_bytes: std::fs::metadata(crate::store::state_path(data_dir))
            .map(|meta| meta.len())
            .unwrap_or(0),
        turbo_until: 0,
    }
}
