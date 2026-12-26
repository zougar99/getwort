//! The SQLite backend for [`Store`](crate::store::Store).
//!
//! Stage 1 (#34) put persistence behind a trait so that this file could exist
//! without any caller changing: `store.rs` explains the contract, this file is
//! one implementation of it. The design decisions are written in
//! `docs/architecture/STAGE1-STORE.md` §4; what matters here:
//!
//! * **One trait call = one transaction.** `save_state` replaces the download
//!   rows, the settings row and the lifetime counter inside a single transaction,
//!   so a crash leaves the previous state rather than half of a new one.
//! * **WAL, a busy timeout, and synchronous=NORMAL.** The engine writes from one
//!   thread today; WAL means a second reader (a CLI, a future exporter) does not
//!   block a save, and the timeout means "locked" is a short wait rather than an
//!   error.
//! * **`user_version` is the schema version.** A database written by a newer
//!   build is refused with a message that names both versions, instead of being
//!   read with the wrong column meanings.
//! * **The token stays a file.** `api_token` is written `0600` by the same code
//!   the JSON store uses. A database is copied, backed up and attached to bug
//!   reports; a file with an explicit mode is easier to audit.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension};

use crate::dna::Dna;
use crate::history::History;
use crate::store::{Snapshot, Store, StoreError};
use crate::types::{Download, Settings};

/// Bumped whenever the schema below changes; `migrate` rolls forward.
const SCHEMA_VERSION: i64 = 1;

/// Everything the engine stores, in SQL. Created exactly once, inside a
/// transaction, when `user_version` is 0.
const SCHEMA_V1: &str = "
    CREATE TABLE IF NOT EXISTS meta (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS settings (
        id   INTEGER PRIMARY KEY CHECK (id = 1),
        json TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS downloads (
        id       TEXT PRIMARY KEY,
        position INTEGER NOT NULL,
        status   TEXT NOT NULL,
        url      TEXT NOT NULL,
        json     TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS downloads_position ON downloads (position);
    CREATE TABLE IF NOT EXISTS history_entries (
        id   TEXT PRIMARY KEY,
        json TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS history_daily (
        day   TEXT PRIMARY KEY,
        bytes INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS history_hosts (
        host TEXT PRIMARY KEY,
        json TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS dna_entries (
        id   TEXT PRIMARY KEY,
        json TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS hosts (
        host     TEXT PRIMARY KEY,
        sockets  INTEGER NOT NULL,
        saved_ms INTEGER NOT NULL
    );
";

/// A `Store` backed by one SQLite database file.
pub struct SqliteStore {
    root: PathBuf,
    db: PathBuf,
    /// One connection behind one lock. The trait's calls are coarse (a whole
    /// document at a time), so contention is a non-issue; WAL still lets an
    /// outside reader look at the file while a save is in flight.
    conn: Mutex<Connection>,
}

impl SqliteStore {
    pub fn open(root: &Path) -> Result<SqliteStore, StoreError> {
        std::fs::create_dir_all(root).map_err(|error| StoreError::Io {
            path: root.to_path_buf(),
            source: error,
        })?;
        let db = root.join("getwort.db");
        let conn = Connection::open(&db).map_err(|error| StoreError::Backend(format!("open {}: {error}", db.display())))?;
        conn.busy_timeout(Duration::from_millis(5000))
            .map_err(|error| StoreError::Backend(format!("busy_timeout: {error}")))?;
        // `PRAGMA journal_mode` answers with the mode it settled on, so it is a
        // query, not an execute.
        let mode: String = conn
            .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
            .map_err(|error| StoreError::Backend(format!("journal_mode: {error}")))?;
        if !mode.eq_ignore_ascii_case("wal") {
            // Not fatal — a network filesystem can refuse WAL — but the operator
            // deserves to know why two writes may now block each other.
            log::warn!("sqlite: journal_mode is {mode}, not WAL");
        }
        conn.execute_batch("PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;")
            .map_err(|error| StoreError::Backend(format!("pragmas: {error}")))?;

        let store = SqliteStore {
            root: root.to_path_buf(),
            db,
            conn: Mutex::new(conn),
        };
        store.migrate()?;
        Ok(store)
    }

    /// Roll the schema forward to `SCHEMA_VERSION`, or refuse a database that is
    /// from the future.
    ///
    /// Every step runs inside its own transaction and sets `user_version` in the
    /// same transaction, so a crash mid-migration leaves the old version intact
    /// and `migrate` simply runs again.
    fn migrate(&self) -> Result<(), StoreError> {
        let conn = self.lock();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(backend)?;
        if version > SCHEMA_VERSION {
            return Err(StoreError::Backend(format!(
                "{} holds schema v{version}; this build understands v{SCHEMA_VERSION}. Use a newer GetWort, or move the file aside.",
                self.db.display()
            )));
        }
        if version < 1 {
            let tx = conn.unchecked_transaction().map_err(backend)?;
            tx.execute_batch(SCHEMA_V1).map_err(backend)?;
            tx.pragma_update(None, "user_version", 1).map_err(backend)?;
            tx.commit().map_err(backend)?;
            log::info!("sqlite: created schema v1 in {}", self.db.display());
        }
        // Future steps go here: `if version < 2 { ... }`, each in its own
        // transaction, each setting `user_version` inside it.
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        // A poisoned lock means a previous write panicked mid-transaction; the
        // transaction is already rolled back by SQLite, and refusing to serve the
        // rest of the session would be worse than continuing.
        self.conn.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Bring an existing JSON profile into SQLite, once.
    ///
    /// Returns `true` when something was imported. The JSON files are renamed to
    /// `*.migrated-<ms>` rather than deleted: if the import is wrong, the user's
    /// data is still on disk, and the previous build can still read it.
    pub fn import_json(&self) -> Result<bool, StoreError> {
        {
            let conn = self.lock();
            let already: Option<String> = conn
                .query_row("SELECT value FROM meta WHERE key = 'all_time_downloaded'", [], |row| row.get(0))
                .optional()
                .map_err(backend)?;
            let downloads: i64 = conn
                .query_row("SELECT COUNT(*) FROM downloads", [], |row| row.get(0))
                .map_err(backend)?;
            if already.is_some() || downloads > 0 {
                return Ok(false);
            }
        }

        let snapshot = crate::store::load(&self.root);
        let history = crate::history::load(&self.root);
        let dna = crate::dna::load(&self.root);
        let hosts = crate::hosts::load_remembered(&self.root);
        let learned: Vec<(String, usize)> = hosts
            .into_iter()
            .map(|(host, limit, _age)| (host, limit))
            .collect();

        self.save_state(&snapshot.settings, &snapshot.downloads, snapshot.all_time_downloaded)?;
        self.save_history(&history)?;
        self.save_dna(&dna)?;
        self.save_hosts(&learned)?;

        let stamp = crate::util::now_ms();
        for name in ["state.json", "history.json", "dna.json", "hosts.json"] {
            let from = self.root.join(name);
            if from.is_file() {
                let to = self.root.join(format!("{name}.migrated-{stamp}"));
                if let Err(error) = std::fs::rename(&from, &to) {
                    // The data is already in the database; a file we could not
                    // move is a note in the log, not a failed migration.
                    log::warn!("sqlite: could not archive {}: {error}", from.display());
                }
            }
        }
        log::info!(
            "sqlite: imported {} download(s), {} history entr(ies) from the JSON profile",
            snapshot.downloads.len(),
            history.entries.len()
        );
        Ok(true)
    }

    fn rows<'a, T: Send + 'static>(
        &self,
        sql: &str,
        map: impl Fn(&rusqlite::Row<'_>) -> rusqlite::Result<T> + 'a,
    ) -> Result<Vec<T>, StoreError> {
        let conn = self.lock();
        let mut statement = conn.prepare(sql).map_err(backend)?;
        let rows = statement.query_map([], map).map_err(backend)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(backend)?);
        }
        Ok(out)
    }
}

fn backend(error: rusqlite::Error) -> StoreError {
    StoreError::Backend(error.to_string())
}

fn encode<T: serde::Serialize>(value: &T) -> Result<String, StoreError> {
    serde_json::to_string(value).map_err(|error| StoreError::Encode(error.to_string()))
}

fn decode<T: serde::de::DeserializeOwned>(json: &str) -> Result<T, StoreError> {
    serde_json::from_str(json).map_err(|error| StoreError::Encode(error.to_string()))
}

impl Store for SqliteStore {
    fn root(&self) -> &Path {
        &self.root
    }

    fn load(&self) -> Result<Snapshot, StoreError> {
        let conn = self.lock();
        let settings_json: Option<String> = conn
            .query_row("SELECT json FROM settings WHERE id = 1", [], |row| row.get(0))
            .optional()
            .map_err(backend)?;
        let settings: Settings = match settings_json {
            Some(json) => decode(&json)?,
            None => Settings::default(),
        };
        let all_time: u64 = conn
            .query_row("SELECT value FROM meta WHERE key = 'all_time_downloaded'", [], |row| row.get::<_, String>(0))
            .optional()
            .map_err(backend)?
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        let mut statement = conn
            .prepare("SELECT json FROM downloads ORDER BY position ASC")
            .map_err(backend)?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0)).map_err(backend)?;
        let mut downloads = Vec::new();
        for row in rows {
            downloads.push(decode::<Download>(&row.map_err(backend)?)?);
        }
        Ok(Snapshot {
            settings,
            downloads,
            all_time_downloaded: all_time,
        })
    }

    fn save_state(&self, settings: &Settings, downloads: &[Download], all_time: u64) -> Result<(), StoreError> {
        let settings_json = encode(settings)?;
        let mut rows = Vec::with_capacity(downloads.len());
        for (position, download) in downloads.iter().enumerate() {
            let json = encode(download)?;
            let status = serde_json::to_value(&download.status)
                .ok()
                .and_then(|value| value.as_str().map(str::to_string))
                .unwrap_or_default();
            rows.push((download.id.clone(), position as i64, status, download.url.clone(), json));
        }

        let conn = self.lock();
        let tx = conn.unchecked_transaction().map_err(backend)?;
        tx.execute("DELETE FROM downloads", []).map_err(backend)?;
        {
            let mut statement = tx
                .prepare("INSERT INTO downloads (id, position, status, url, json) VALUES (?1, ?2, ?3, ?4, ?5)")
                .map_err(backend)?;
            for (id, position, status, url, json) in &rows {
                statement
                    .execute(params![id, position, status, url, json])
                    .map_err(backend)?;
            }
        }
        tx.execute(
            "INSERT INTO settings (id, json) VALUES (1, ?1) ON CONFLICT(id) DO UPDATE SET json = excluded.json",
            params![settings_json],
        )
        .map_err(backend)?;
        tx.execute(
            "INSERT INTO meta (key, value) VALUES ('all_time_downloaded', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![all_time.to_string()],
        )
        .map_err(backend)?;
        tx.commit().map_err(backend)
    }

    fn load_history(&self) -> History {
        let mut history = History::default();
        // Reads are infallible by contract (a lost log must not stop downloads),
        // so a failed query is logged once and answered with an empty ledger.
        match self.rows("SELECT json FROM history_entries", |row| row.get::<_, String>(0)) {
            Ok(rows) => {
                for json in rows {
                    match decode(&json) {
                        Ok(entry) => history.entries.push(entry),
                        Err(error) => log::warn!("sqlite: skipping a history row: {error}"),
                    }
                }
            }
            Err(error) => log::warn!("sqlite: history could not be read: {error}"),
        }
        match self.rows("SELECT day, bytes FROM history_daily", |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        }) {
            Ok(rows) => {
                for (day, bytes) in rows {
                    history.daily.insert(day, bytes.max(0) as u64);
                }
            }
            Err(error) => log::warn!("sqlite: daily totals could not be read: {error}"),
        }
        match self.rows("SELECT host, json FROM history_hosts", |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        }) {
            Ok(rows) => {
                for (host, json) in rows {
                    match decode(&json) {
                        Ok(totals) => {
                            history.hosts.insert(host, totals);
                        }
                        Err(error) => log::warn!("sqlite: skipping a host total: {error}"),
                    }
                }
            }
            Err(error) => log::warn!("sqlite: host totals could not be read: {error}"),
        }
        history
    }

    fn load_dna(&self) -> Dna {
        let mut dna = Dna::default();
        match self.rows("SELECT json FROM dna_entries", |row| row.get::<_, String>(0)) {
            Ok(rows) => {
                for json in rows {
                    match decode(&json) {
                        Ok(entry) => dna.entries.push(entry),
                        Err(error) => log::warn!("sqlite: skipping a DNA row: {error}"),
                    }
                }
            }
            Err(error) => log::warn!("sqlite: dna could not be read: {error}"),
        }
        dna
    }

    fn load_hosts(&self) -> Vec<(String, usize, Duration)> {
        let now = crate::util::now_ms();
        match self.rows("SELECT host, sockets, saved_ms FROM hosts", |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        }) {
            Ok(rows) => rows
                .into_iter()
                .filter(|(host, sockets, _)| *sockets >= 1 && !host.trim().is_empty())
                .map(|(host, sockets, saved_ms)| {
                    let age = now.saturating_sub(saved_ms.max(0) as u64);
                    (host, sockets as usize, Duration::from_millis(age))
                })
                .collect(),
            Err(error) => {
                log::warn!("sqlite: remembered hosts could not be read: {error}");
                Vec::new()
            }
        }
    }

    fn save_history(&self, history: &History) -> Result<(), StoreError> {
        let conn = self.lock();
        let tx = conn.unchecked_transaction().map_err(backend)?;
        tx.execute("DELETE FROM history_entries", []).map_err(backend)?;
        tx.execute("DELETE FROM history_daily", []).map_err(backend)?;
        tx.execute("DELETE FROM history_hosts", []).map_err(backend)?;
        {
            let mut statement = tx
                .prepare("INSERT OR REPLACE INTO history_entries (id, json) VALUES (?1, ?2)")
                .map_err(backend)?;
            for entry in &history.entries {
                statement.execute(params![entry.id, encode(entry)?]).map_err(backend)?;
            }
        }
        {
            let mut statement = tx
                .prepare("INSERT OR REPLACE INTO history_daily (day, bytes) VALUES (?1, ?2)")
                .map_err(backend)?;
            for (day, bytes) in &history.daily {
                statement.execute(params![day, *bytes as i64]).map_err(backend)?;
            }
        }
        {
            let mut statement = tx
                .prepare("INSERT OR REPLACE INTO history_hosts (host, json) VALUES (?1, ?2)")
                .map_err(backend)?;
            for (host, totals) in &history.hosts {
                statement.execute(params![host, encode(totals)?]).map_err(backend)?;
            }
        }
        tx.commit().map_err(backend)
    }

    fn save_dna(&self, dna: &Dna) -> Result<(), StoreError> {
        let conn = self.lock();
        let tx = conn.unchecked_transaction().map_err(backend)?;
        tx.execute("DELETE FROM dna_entries", []).map_err(backend)?;
        {
            let mut statement = tx
                .prepare("INSERT OR REPLACE INTO dna_entries (id, json) VALUES (?1, ?2)")
                .map_err(backend)?;
            for entry in &dna.entries {
                statement.execute(params![entry.id, encode(entry)?]).map_err(backend)?;
            }
        }
        tx.commit().map_err(backend)
    }

    fn save_hosts(&self, learned: &[(String, usize)]) -> Result<(), StoreError> {
        let now = crate::util::now_ms() as i64;
        let conn = self.lock();
        let tx = conn.unchecked_transaction().map_err(backend)?;
        tx.execute("DELETE FROM hosts", []).map_err(backend)?;
        {
            let mut statement = tx
                .prepare("INSERT OR REPLACE INTO hosts (host, sockets, saved_ms) VALUES (?1, ?2, ?3)")
                .map_err(backend)?;
            for (host, sockets) in learned {
                statement
                    .execute(params![host, *sockets as i64, now])
                    .map_err(backend)?;
            }
        }
        tx.commit().map_err(backend)
    }

    /// The token is a file, not a row: `0600`, removed when emptied, exactly as
    /// the JSON store does it. See the module comments.
    fn save_token(&self, token: &str) -> Result<(), StoreError> {
        crate::store::save_token(&self.root, token).map_err(|error| StoreError::io(&self.root, error))
    }

    fn read_token(&self) -> Option<String> {
        crate::store::read_token(&self.root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::contract;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "getwort-sqlite-{name}-{}-{}",
            std::process::id(),
            crate::util::now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A `Download` with every field that has no serde default — built through
    /// serde so the fixture cannot drift from the struct.
    fn sample_download(id: &str) -> Download {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "url": "https://example.com/a.bin",
            "fileName": "a.bin",
            "dir": "/tmp",
            "filePath": "/tmp/a.bin",
            "partPath": "/tmp/a.bin.part",
            "size": 10,
            "downloaded": 0,
            "status": "paused",
            "createdAt": 1,
            "speed": 0.0,
            "eta": serde_json::Value::Null,
            "connections": 4,
            "activeConnections": 0,
            "resumable": true,
            "attempts": 0,
            "segments": []
        }))
        .expect("a download")
    }

    #[test]
    fn the_sqlite_store_satisfies_the_same_contract() {
        let dir = temp_dir("contract");
        let store = SqliteStore::open(&dir).expect("opens");
        contract(&store);
        assert!(dir.join("getwort.db").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_database_is_in_wal_mode() {
        let dir = temp_dir("wal");
        let store = SqliteStore::open(&dir).expect("opens");
        let mode: String = store
            .lock()
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .expect("pragma");
        assert_eq!(mode.to_lowercase(), "wal");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_transaction_that_does_not_commit_leaves_nothing_behind() {
        // The property every save relies on: an interrupted write is invisible.
        let dir = temp_dir("rollback");
        let store = SqliteStore::open(&dir).expect("opens");
        {
            let mut conn = store.lock();
            let tx = conn.transaction().expect("begin");
            tx.execute(
                "INSERT INTO downloads (id, position, status, url, json) VALUES ('x', 0, 'paused', 'u', '{}')",
                [],
            )
            .expect("insert");
            // Dropped without `commit()`: SQLite rolls back.
        }
        let count: i64 = store
            .lock()
            .query_row("SELECT COUNT(*) FROM downloads", [], |row| row.get(0))
            .expect("count");
        assert_eq!(count, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_database_from_a_newer_build_is_refused_not_guessed() {
        let dir = temp_dir("future");
        {
            let store = SqliteStore::open(&dir).expect("opens");
            store
                .lock()
                .execute_batch("PRAGMA user_version = 99")
                .expect("bump");
        }
        // Not `expect_err`: the store holds a connection and deliberately does not
        // implement `Debug` just to make a test message prettier.
        let error = match SqliteStore::open(&dir) {
            Ok(_) => panic!("a newer schema must be refused, not opened"),
            Err(error) => error,
        };
        let text = error.to_string();
        assert!(text.contains("v99"), "it names the version it found: {text}");
        assert!(text.contains("v1"), "and the one this build knows: {text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_json_profile_is_imported_once_and_the_files_are_kept() {
        let dir = temp_dir("import");
        // A JSON profile written by the current build, exactly as the engine leaves it.
        let json = crate::store::JsonStore::new(dir.clone());
        let mut settings = Settings::default();
        settings.download_dir = "/tmp/imported".to_string();
        let download = sample_download("d-1");
        json.save_state(&settings, std::slice::from_ref(&download), 2048)
            .expect("json state");
        let mut history = History::default();
        history.record(crate::history::HistoryEntry {
            id: "h-1".to_string(),
            file_name: "a.bin".to_string(),
            dir: "/tmp".to_string(),
            url: "https://example.com/a.bin".to_string(),
            host: "example.com".to_string(),
            size: 10,
            started_at: None,
            completed_at: 1,
            average: 1.0,
            checksum: None,
            verified: None,
        });
        json.save_history(&history).expect("json history");

        let sqlite = SqliteStore::open(&dir).expect("opens");
        assert!(sqlite.import_json().expect("import"), "the first import runs");
        let snapshot = sqlite.load().expect("loads");
        assert_eq!(snapshot.all_time_downloaded, 2048);
        assert_eq!(snapshot.downloads.len(), 1);
        assert_eq!(snapshot.downloads[0].url, "https://example.com/a.bin");
        assert_eq!(snapshot.settings.download_dir, "/tmp/imported");
        assert_eq!(sqlite.load_history().entries.len(), 1, "history came across");

        // The originals are kept, under a name that says what happened to them.
        let kept = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .any(|name| name.starts_with("state.json.migrated-"));
        assert!(kept, "state.json is archived, not deleted");

        // A second call is a no-op: importing twice must not duplicate anything.
        assert!(!sqlite.import_json().expect("second import"), "imports once");
        assert_eq!(sqlite.load().expect("loads").downloads.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_newer_record_wins_across_a_reopen() {
        // Not a crash test — an honest one: close, reopen, read the same bytes.
        let dir = temp_dir("reopen");
        {
            let store = SqliteStore::open(&dir).expect("opens");
            let mut settings = Settings::default();
            settings.max_concurrent = 7;
            store.save_state(&settings, &[], 9).expect("save");
        }
        let store = SqliteStore::open(&dir).expect("reopens");
        let snapshot = store.load().expect("loads");
        assert_eq!(snapshot.all_time_downloaded, 9);
        assert_eq!(snapshot.settings.max_concurrent, 7);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
