//! Crash-safe JSON persistence for settings and the download list.

use crate::types::{Download, Settings};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(serde::Serialize, serde::Deserialize)]
struct Persisted {
    #[serde(default = "version")]
    version: u32,
    #[serde(default)]
    settings: Settings,
    #[serde(default)]
    downloads: Vec<Download>,
    /// Lifetime counter, kept across restarts (statistics panel).
    #[serde(default)]
    all_time_downloaded: u64,
}

/// Everything `state.json` holds.
pub struct Snapshot {
    pub settings: Settings,
    pub downloads: Vec<Download>,
    pub all_time_downloaded: u64,
}

fn version() -> u32 {
    1
}

pub fn state_path(data_dir: &Path) -> PathBuf {
    data_dir.join("state.json")
}

pub fn load(data_dir: &Path) -> Snapshot {
    let empty = || Snapshot {
        settings: Settings::default(),
        downloads: Vec::new(),
        all_time_downloaded: 0,
    };
    let path = state_path(data_dir);
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(_) => return empty(),
    };
    match serde_json::from_str::<Persisted>(&raw) {
        Ok(state) => Snapshot {
            settings: state.settings,
            downloads: state.downloads,
            all_time_downloaded: state.all_time_downloaded,
        },
        Err(_) => {
            // Keep the broken file for debugging, start clean.
            let backup = data_dir.join(format!("state.json.broken-{}", crate::util::now_ms()));
            let _ = fs::rename(&path, backup);
            empty()
        }
    }
}

/// Write the state atomically: temp file then rename over the real one.
pub fn save(data_dir: &Path, settings: &Settings, downloads: &[Download], all_time: u64) {
    let payload = Persisted {
        version: 1,
        settings: settings.clone(),
        downloads: downloads.to_vec(),
        all_time_downloaded: all_time,
    };
    let Ok(text) = serde_json::to_string(&payload) else {
        return;
    };
    if fs::create_dir_all(data_dir).is_err() {
        return;
    }
    let path = state_path(data_dir);
    let tmp = data_dir.join("state.json.tmp");
    if fs::write(&tmp, text).is_err() {
        return;
    }
    if fs::rename(&tmp, &path).is_err() {
        // Windows can refuse to replace; try once more after removing.
        let _ = fs::remove_file(&path);
        let _ = fs::rename(&tmp, &path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_reads_state() {
        let dir = std::env::temp_dir().join(format!("getwort-store-{}", crate::util::now_ms()));
        let mut settings = Settings::default();
        settings.max_concurrent = 7;
        save(&dir, &settings, &[], 42);
        let snapshot = load(&dir);
        assert_eq!(snapshot.settings.max_concurrent, 7);
        assert!(snapshot.downloads.is_empty());
        assert_eq!(snapshot.all_time_downloaded, 42);
        let _ = fs::remove_dir_all(&dir);
    }
}
