//! Finished-download history, the per-day totals behind the calendar and the
//! per-host totals in Statistics.
//!
//! Lives in its own `history.json` instead of `state.json`: it is append-only,
//! grows to a few hundred entries and must never slow down a state save.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Finished downloads kept on disk; the rest is dropped oldest-first.
pub const CAP: usize = 500;

/// Days kept in the calendar (a bit more than a year).
pub const DAYS_KEPT: usize = 400;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: String,
    pub file_name: String,
    pub dir: String,
    pub url: String,
    /// Host the bytes came from; also feeds the per-host totals.
    #[serde(default)]
    pub host: String,
    pub size: u64,
    #[serde(default)]
    pub started_at: Option<u64>,
    pub completed_at: u64,
    /// Bytes per second over the transfer; 0 when the start time was lost.
    #[serde(default)]
    pub average: f64,
    #[serde(default)]
    pub checksum: Option<String>,
    #[serde(default)]
    pub verified: Option<bool>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostTotals {
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub files: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct History {
    /// Newest first.
    #[serde(default)]
    pub entries: Vec<HistoryEntry>,
    /// `YYYY-MM-DD` (UTC) → bytes finished that day.
    #[serde(default)]
    pub daily: BTreeMap<String, u64>,
    /// Host → lifetime bytes and file count.
    #[serde(default)]
    pub hosts: BTreeMap<String, HostTotals>,
}

pub fn history_path(data_dir: &Path) -> PathBuf {
    data_dir.join("history.json")
}

/// Read `history.json`; a missing or broken file is simply an empty history.
pub fn load(data_dir: &Path) -> History {
    let Ok(raw) = fs::read_to_string(history_path(data_dir)) else {
        return History::default();
    };
    serde_json::from_str::<History>(&raw).unwrap_or_default()
}

impl History {
    /// Atomic write: temp file, then rename over the real one.
    pub fn save(&self, data_dir: &Path) {
        let Ok(text) = serde_json::to_string(&self) else {
            return;
        };
        if fs::create_dir_all(data_dir).is_err() {
            return;
        }
        let path = history_path(data_dir);
        let tmp = data_dir.join("history.json.tmp");
        if fs::write(&tmp, text).is_err() {
            return;
        }
        if fs::rename(&tmp, &path).is_err() {
            // Windows refuses to replace an open file sometimes.
            let _ = fs::remove_file(&path);
            let _ = fs::rename(&tmp, &path);
        }
    }

    /// Add a finished download: history, the day bucket and the host totals.
    pub fn record(&mut self, entry: HistoryEntry) {
        let day = day_key(entry.completed_at);
        *self.daily.entry(day).or_insert(0) += entry.size;
        let totals = self.hosts.entry(entry.host.clone()).or_default();
        totals.bytes += entry.size;
        totals.files += 1;

        self.entries.insert(0, entry);
        if self.entries.len() > CAP {
            self.entries.truncate(CAP);
        }
        while self.daily.len() > DAYS_KEPT {
            let Some(oldest) = self.daily.keys().next().cloned() else {
                break;
            };
            self.daily.remove(&oldest);
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Bytes finished since midnight UTC today.
    pub fn today(&self, now: u64) -> u64 {
        self.daily.get(&day_key(now)).copied().unwrap_or(0)
    }
}

/// `YYYY-MM-DD` in UTC for a unix-millisecond timestamp.
pub fn day_key(ms: u64) -> String {
    let (year, month, day) = civil_from_days((ms / 86_400_000) as i64);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Days since 1970-01-01 → civil date (Howard Hinnant's algorithm, valid for any
/// day count we will ever see).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32; // [1, 12]
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, size: u64, at: u64, host: &str) -> HistoryEntry {
        HistoryEntry {
            id: name.to_string(),
            file_name: name.to_string(),
            dir: "/tmp".to_string(),
            url: format!("https://{host}/{name}"),
            host: host.to_string(),
            size,
            started_at: Some(at.saturating_sub(60_000)),
            completed_at: at,
            average: size as f64 / 60.0,
            checksum: None,
            verified: None,
        }
    }

    #[test]
    fn days_are_computed_the_long_way() {
        assert_eq!(day_key(0), "1970-01-01");
        assert_eq!(day_key(86_400_000), "1970-01-02");
        assert_eq!(day_key(1_704_067_200_000), "2024-01-01");
        assert_eq!(day_key(1_703_980_800_000), "2023-12-31");
    }

    #[test]
    fn recording_fills_history_day_and_host() {
        let mut history = History::default();
        let at = 1_704_067_200_000; // 2024-01-01T00:00Z
        history.record(entry("a.iso", 1_000, at, "cdn.example.org"));
        history.record(entry("b.iso", 2_500, at + 3_600_000, "cdn.example.org"));
        history.record(entry("c.iso", 500, at + 86_400_000, "mirror.example.net"));

        assert_eq!(history.entries.len(), 3);
        assert_eq!(history.entries[0].file_name, "c.iso", "newest first");
        assert_eq!(history.daily.get("2024-01-01"), Some(&3_500));
        assert_eq!(history.daily.get("2024-01-02"), Some(&500));
        assert_eq!(history.hosts["cdn.example.org"].bytes, 3_500);
        assert_eq!(history.hosts["cdn.example.org"].files, 2);
        assert_eq!(history.today(at + 3_600_000), 3_500);
    }

    #[test]
    fn history_is_capped_and_can_be_cleared() {
        let mut history = History::default();
        for index in 0..(CAP + 25) {
            history.record(entry(
                &format!("file-{index}.bin"),
                10,
                1_704_067_200_000 + index as u64,
                "cdn.example.org",
            ));
        }
        assert_eq!(history.entries.len(), CAP);
        history.clear();
        assert!(history.entries.is_empty());
        // The calendar and the host totals survive a clear: they are totals.
        assert!(!history.daily.is_empty());
    }

    #[test]
    fn a_file_round_trips_through_disk() {
        let dir = std::env::temp_dir().join(format!(
            "getwort-history-{}",
            crate::util::now_ms()
        ));
        let mut history = History::default();
        history.record(entry("x.iso", 42, 1_704_067_200_000, "cdn.example.org"));
        history.save(&dir);

        let loaded = load(&dir);
        assert_eq!(loaded.entries.len(), 1);
        assert_eq!(loaded.entries[0].size, 42);
        assert_eq!(loaded.daily.get("2024-01-01"), Some(&42));
        let _ = fs::remove_dir_all(&dir);
    }
}
