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
}

fn version() -> u32 {
    1
}

pub fn state_path(data_dir: &Path) -> PathBuf {
    data_dir.join("state.json")
}

pub fn load(data_dir: &Path) -> (Settings, Vec<Download>) {
    let path = state_path(data_dir);
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(_) => return (Settings::default(), Vec::new()),
    };
    match serde_json::from_str::<Persisted>(&raw) {
        Ok(state) => (state.settings, state.downloads),
        Err(_) => {
            // Keep the broken file for debugging, start clean.
            let backup = data_dir.join(format!("state.json.broken-{}", crate::util::now_ms()));
            let _ = fs::rename(&path, backup);
            (Settings::default(), Vec::new())
        }
    }
}

/// Write the state atomically: temp file then rename over the real one.
pub fn save(data_dir: &Path, settings: &Settings, downloads: &[Download]) {
    let payload = Persisted {
        version: 1,
        settings: settings.clone(),
        downloads: downloads.to_vec(),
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
        save(&dir, &settings, &[]);
        let (loaded, downloads) = load(&dir);
        assert_eq!(loaded.max_concurrent, 7);
        assert!(downloads.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
