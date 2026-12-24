//! Crash-safe JSON persistence for settings and the download list.

use crate::types::{Download, Settings};
use std::fs;
use std::io::Write;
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
    // The bytes have to reach the disk before the rename publishes them:
    // `rename` is atomic visibility, not durability. A crash between the two
    // used to leave a state.json that had never been flushed (audit F-25).
    {
        let Ok(mut file) = fs::File::create(&tmp) else {
            return;
        };
        if file.write_all(text.as_bytes()).is_err() {
            return;
        }
        if file.sync_all().is_err() {
            return;
        }
    }
    if fs::rename(&tmp, &path).is_err() {
        // Windows can refuse to replace; try once more after removing.
        let _ = fs::remove_file(&path);
        let _ = fs::rename(&tmp, &path);
    }
    // And the directory entry, or a crash can undo the rename and bring back
    // the previous file. Windows refuses to open a directory this way, which is
    // why the result is ignored rather than reported.
    if let Some(dir) = path.parent() {
        if let Ok(handle) = fs::File::open(dir) {
            let _ = handle.sync_all();
        }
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
