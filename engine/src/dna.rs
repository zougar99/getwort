//! File DNA: the identity of every file GetWort finished.
//!
//! A download manager forgets a file the moment it is renamed into place. Here
//! every finished file gets an entry with where it came from, how big it is, the
//! hash that proves it is still the same file, and a verdict from the last check:
//!
//! * `unknown` — recorded, never hashed (a 40 GiB ISO should not be read twice);
//! * `ok` — the size and hash on disk still match what was recorded;
//! * `changed` — the bytes differ (an editor, another program, corruption);
//! * `missing` — the path no longer exists.
//!
//! The ledger lives in its own `dna.json` for the same reason `history.json`
//! does: it grows and is written far more often than `state.json`, which must
//! stay small and cheap to save.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

use crate::types::Download;

/// Entries kept on disk; the oldest go first.
pub const CAP: usize = 1000;

/// What the last check said.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DnaState {
    Unknown,
    Ok,
    Changed,
    Missing,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DnaEntry {
    /// The download id that produced it — how the Finished page joins the two.
    pub id: String,
    pub file_name: String,
    pub dir: String,
    pub path: String,
    pub url: String,
    #[serde(default)]
    pub host: String,
    pub size: u64,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default = "default_state")]
    pub state: DnaState,
    /// Milliseconds since the epoch of the last verification.
    #[serde(default)]
    pub checked_at: Option<u64>,
    pub recorded_at: u64,
    /// How many times the file was seen to change on disk.
    #[serde(default)]
    pub versions: u32,
    /// The checksum the download itself was asked to verify, if any.
    #[serde(default)]
    pub expected: Option<String>,
}

fn default_state() -> DnaState {
    DnaState::Unknown
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dna {
    /// Newest first.
    #[serde(default)]
    pub entries: Vec<DnaEntry>,
}

pub fn dna_path(data_dir: &Path) -> PathBuf {
    data_dir.join("dna.json")
}

/// Read `dna.json`; a missing or broken file is simply an empty ledger.
pub fn load(data_dir: &Path) -> Dna {
    let Ok(raw) = fs::read_to_string(dna_path(data_dir)) else {
        return Dna::default();
    };
    serde_json::from_str::<Dna>(&raw).unwrap_or_default()
}

impl Dna {
    /// Atomic write: temp file, then rename over the real one.
    pub fn save(&self, data_dir: &Path) {
        let Ok(text) = serde_json::to_string(self) else {
            return;
        };
        let path = dna_path(data_dir);
        let temp = path.with_extension("json.tmp");
        if fs::write(&temp, text).is_ok() {
            let _ = fs::rename(&temp, &path);
        }
    }

    /// Add (or refresh) the entry for a finished download. Re-downloading the
    /// same id keeps its history instead of duplicating it.
    pub fn record(&mut self, download: &Download, at: u64) {
        let host = download
            .url
            .split('/')
            .nth(2)
            .unwrap_or_default()
            .to_string();
        let entry = DnaEntry {
            id: download.id.clone(),
            file_name: download.file_name.clone(),
            dir: download.dir.clone(),
            path: download.file_path.clone(),
            url: download.url.clone(),
            host,
            size: download.size,
            sha256: None,
            state: DnaState::Unknown,
            checked_at: None,
            recorded_at: at,
            versions: 0,
            expected: download.checksum.clone(),
        };
        if let Some(existing) = self.entries.iter_mut().find(|item| item.id == entry.id) {
            // Keep whatever we already proved; only the location may have moved.
            existing.file_name = entry.file_name;
            existing.dir = entry.dir;
            existing.path = entry.path;
            existing.url = entry.url;
            existing.host = entry.host;
            existing.size = entry.size;
            existing.expected = entry.expected;
            return;
        }
        self.entries.insert(0, entry);
        self.entries.truncate(CAP);
    }

    pub fn find(&self, id: &str) -> Option<&DnaEntry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// Point the entry at a new path — after a pipeline moved or renamed it.
    pub fn relocate(&mut self, id: &str, dir: &str, file_name: &str, path: &str) {
        if let Some(entry) = self.entries.iter_mut().find(|item| item.id == id) {
            entry.dir = dir.to_string();
            entry.file_name = file_name.to_string();
            entry.path = path.to_string();
        }
    }

    /// Re-read the file and say whether it is still the same file.
    pub fn verify(&mut self, id: &str, at: u64) -> Result<DnaEntry, String> {
        let index = self
            .entries
            .iter()
            .position(|entry| entry.id == id)
            .ok_or_else(|| format!("No DNA entry for {id}"))?;

        let path = self.entries[index].path.clone();
        let size = fs::metadata(&path).map(|meta| meta.len());
        let Ok(size) = size else {
            let entry = &mut self.entries[index];
            entry.state = DnaState::Missing;
            entry.checked_at = Some(at);
            return Ok(entry.clone());
        };

        let hash = crate::job::hash_file(&path, "sha256").map_err(|error| error.to_string())?;
        let entry = &mut self.entries[index];
        let changed = match (entry.sha256.as_deref(), entry.expected.as_deref()) {
            (Some(known), _) => !known.eq_ignore_ascii_case(&hash),
            (None, Some(expected)) => !expected.eq_ignore_ascii_case(&hash),
            (None, None) => false,
        };
        if changed {
            entry.versions = entry.versions.saturating_add(1);
            entry.state = DnaState::Changed;
        } else {
            entry.state = DnaState::Ok;
        }
        entry.size = size;
        entry.sha256 = Some(hash);
        entry.checked_at = Some(at);
        Ok(entry.clone())
    }

    /// How many entries exist and how many of them are not `ok`/`unknown`.
    pub fn summary(&self) -> (usize, usize, usize) {
        let missing = self
            .entries
            .iter()
            .filter(|entry| entry.state == DnaState::Missing)
            .count();
        let changed = self
            .entries
            .iter()
            .filter(|entry| entry.state == DnaState::Changed)
            .count();
        (self.entries.len(), missing, changed)
    }

    pub fn forget(&mut self, id: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.id != id);
        before != self.entries.len()
    }
}

/// A short, human-facing fingerprint (`a1b2·c3d4…`).
pub fn short_hash(hash: &str) -> String {
    let head: String = hash.chars().take(8).collect();
    if head.len() < 8 {
        head
    } else {
        format!("{}·{}", &head[..4], &head[4..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(id: &str, path: &str) -> Download {
        Download {
            id: id.to_string(),
            url: format!("https://cdn.example/{id}.bin"),
            urls: Vec::new(),
            category: "Other".to_string(),
            priority: 1,
            limit: 0,
            max_retries: 3,
            final_url: None,
            file_name: format!("{id}.bin"),
            dir: "/tmp/dna".to_string(),
            file_path: path.to_string(),
            part_path: format!("{path}.part"),
            size: 4,
            downloaded: 4,
            status: crate::types::Status::Completed,
            created_at: 1,
            started_at: Some(1),
            completed_at: Some(2),
            speed: 0.0,
            eta: None,
            connections: 1,
            active_connections: 0,
            resumable: true,
            etag: None,
            last_modified: None,
            content_type: None,
            checksum: None,
            checksum_type: None,
            verified: None,
            error: None,
            attempts: 1,
            headers: None,
            manual_start: None,
            auto_named: None,
            note: None,
            scan: None,
            needs_target: false,
            segments: Vec::new(),
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("getwort-dna-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn records_and_caps_newest_first() {
        let mut dna = Dna::default();
        let record = sample("a", "/tmp/dna/a.bin");
        dna.record(&record, 100);
        assert_eq!(dna.entries.len(), 1);
        assert_eq!(dna.entries[0].host, "cdn.example");
        assert_eq!(dna.entries[0].state, DnaState::Unknown);

        // The same id is refreshed, not duplicated.
        dna.record(&sample("a", "/tmp/dna/elsewhere.bin"), 200);
        assert_eq!(dna.entries.len(), 1);
        assert_eq!(dna.entries[0].path, "/tmp/dna/elsewhere.bin");

        for index in 0..(CAP + 5) {
            dna.record(&sample(&format!("id{index}"), "/tmp/dna/x.bin"), 300 + index as u64);
        }
        assert_eq!(dna.entries.len(), CAP);
        assert_eq!(dna.entries[0].id, format!("id{}", CAP + 4));
    }

    #[test]
    fn verify_says_ok_then_changed_then_missing() {
        let dir = temp_dir("verify");
        let path = dir.join("file.bin");
        fs::write(&path, b"hello dna").unwrap();

        let mut dna = Dna::default();
        dna.record(&sample("x", path.to_str().unwrap()), 1);

        let verified = dna.verify("x", 10).unwrap();
        assert_eq!(verified.state, DnaState::Ok);
        assert_eq!(verified.size, 9);
        assert!(verified.sha256.is_some());
        let first_hash = verified.sha256.clone().unwrap();

        // Same bytes, same verdict, and the hash does not drift.
        let again = dna.verify("x", 11).unwrap();
        assert_eq!(again.state, DnaState::Ok);
        assert_eq!(again.sha256.as_deref(), Some(first_hash.as_str()));

        // Tampered file: changed, and the version counter moved.
        fs::write(&path, b"hello dna, but edited").unwrap();
        let changed = dna.verify("x", 12).unwrap();
        assert_eq!(changed.state, DnaState::Changed);
        assert_eq!(changed.versions, 1);
        assert_eq!(dna.summary(), (1, 0, 1));

        fs::remove_file(&path).unwrap();
        let missing = dna.verify("x", 13).unwrap();
        assert_eq!(missing.state, DnaState::Missing);
        // `missing` is the newer, worse verdict: it replaces `changed` rather
        // than being counted twice (one file, one state).
        assert_eq!(dna.summary(), (1, 1, 0));
        assert_eq!(missing.versions, 1, "the change is still on record");

        assert!(dna.verify("nobody", 14).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_known_checksum_counts_as_an_expectation() {
        let dir = temp_dir("expected");
        let path = dir.join("payload.bin");
        fs::write(&path, b"abc").unwrap();

        let mut record = sample("y", path.to_str().unwrap());
        // sha256("abc")
        record.checksum =
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".to_string());

        let mut dna = Dna::default();
        dna.record(&record, 1);
        let verified = dna.verify("y", 2).unwrap();
        assert_eq!(verified.state, DnaState::Ok, "the file matches its checksum");

        record.checksum = Some("0".repeat(64));
        let mut other = Dna::default();
        other.record(&record, 1);
        let wrong = other.verify("y", 2).unwrap();
        assert_eq!(wrong.state, DnaState::Changed);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn survives_a_disk_round_trip() {
        let dir = temp_dir("disk");
        let mut dna = Dna::default();
        dna.record(&sample("z", "/tmp/dna/z.bin"), 5);
        dna.save(&dir);

        let loaded = load(&dir);
        assert_eq!(loaded.entries.len(), 1);
        assert_eq!(loaded.entries[0].id, "z");
        assert_eq!(loaded.summary().0, 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn relocate_and_forget() {
        let mut dna = Dna::default();
        dna.record(&sample("m", "/tmp/dna/m.bin"), 1);
        dna.relocate("m", "/new/dir", "renamed.bin", "/new/dir/renamed.bin");
        assert_eq!(dna.entries[0].path, "/new/dir/renamed.bin");
        assert!(dna.forget("m"));
        assert!(!dna.forget("m"));
        assert!(dna.entries.is_empty());
    }

    #[test]
    fn short_hashes_read_like_a_fingerprint() {
        assert_eq!(short_hash("a1b2c3d4e5f6"), "a1b2·c3d4");
        assert_eq!(short_hash("abc"), "abc");
    }
}
