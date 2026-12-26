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

/// The token file the CLI and the MCP server read (audit S13).
pub const TOKEN_FILE: &str = "api_token";

pub fn token_path(data_dir: &Path) -> PathBuf {
    data_dir.join(TOKEN_FILE)
}

/// Write — or, for an empty token, remove — the file the CLI authenticates with.
///
/// `GETWORT_TOKEN` still works and still wins, but an environment variable leaks
/// into `ps e`, into every child process and into crash dumps; a 0600 file next
/// to `state.json` does not. Owner-only on unix, and created with the mode rather
/// than chmod-ed afterwards, so there is no window in which it is readable.
pub fn save_token(data_dir: &Path, token: &str) -> std::io::Result<()> {
    let path = token_path(data_dir);
    let token = token.trim();
    if token.is_empty() {
        return match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        };
    }
    fs::create_dir_all(data_dir)?;
    let body = format!("{token}\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&path)?;
        file.write_all(body.as_bytes())?;
        file.sync_all()?;
        // An existing file keeps its mode, so set it again for the case where the
        // file was created by an older build.
        fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    {
        fs::write(&path, body.as_bytes())?;
    }
    Ok(())
}

/// Read the token the engine wrote, if there is one.
pub fn read_token(data_dir: &Path) -> Option<String> {
    let text = fs::read_to_string(token_path(data_dir)).ok()?;
    let token = text.trim().to_string();
    if token.is_empty() {
        None
    } else {
        Some(token)
    }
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

    #[test]
    fn the_token_file_round_trips_and_is_owner_only() {
        let dir = std::env::temp_dir().join(format!("getwort-token-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);

        assert_eq!(read_token(&dir), None, "nothing written yet");
        save_token(&dir, "  secret-value\n").expect("write");
        assert_eq!(read_token(&dir).as_deref(), Some("secret-value"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(token_path(&dir)).expect("metadata").permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "only the owner may read the token");
        }

        // Clearing the token removes the file rather than leaving an empty one,
        // so a CLI cannot pick up a blank bearer header.
        save_token(&dir, "").expect("remove");
        assert_eq!(read_token(&dir), None);
        let _ = fs::remove_dir_all(&dir);
    }
}
