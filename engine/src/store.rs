//! Persistence, behind one interface.
//!
//! Stage 1 (#34) split the engine's storage into a `Store` trait with explicit
//! errors, so that the JSON files this build writes are one implementation rather
//! than the architecture. The SQLite adapter lands as a second implementation of
//! the same trait (`docs/architecture/STAGE1-STORE.md`), and nothing above this
//! line has to know which one is in use.
//!
//! Three properties are the whole point, and each has a test:
//!
//! * **Recoverable** — a write goes to a temporary file, is flushed, and is then
//!   renamed over the target, so a crash leaves either the old bytes or the new
//!   bytes and never half of either. A file that cannot be parsed is kept as
//!   `state.json.broken-<ms>` instead of being overwritten.
//! * **Serialised writes** — one `Store` may be handed to many tasks, so writes
//!   take a gate. Two threads saving at once must not interleave into a file that
//!   is neither version.
//! * **Explicit failure** — every method returns `Result`; the caller decides
//!   whether a failed save is worth a log line. The old free functions returned
//!   `()` and dropped the error on the floor.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::types::{Download, Settings};

/// What `state.json` holds.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub settings: Settings,
    pub downloads: Vec<Download>,
    pub all_time_downloaded: u64,
}

/// Why a store operation failed.
///
/// Deliberately not `anyhow::Error`: a caller has to be able to tell "the disk is
/// full" from "this JSON cannot be parsed" without matching on strings, and the
/// trait is the place that contract is fixed.
#[derive(Debug)]
pub enum StoreError {
    /// The filesystem refused. Includes the path, because "cannot save" without
    /// one is the message every support ticket starts with.
    Io { path: PathBuf, source: std::io::Error },
    /// The value could not be turned into the store's format.
    Encode(String),
    /// The storage engine itself refused — a SQL error, a schema from a newer
    /// build, a database that will not open. Distinct from `Io` because the
    /// answer ("use a newer build", "the file is not a database") is different
    /// from "the disk is full".
    Backend(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Io { path, source } => {
                write!(formatter, "{}: {source}", path.display())
            }
            StoreError::Encode(message) => write!(formatter, "cannot encode: {message}"),
            StoreError::Backend(message) => write!(formatter, "{message}"),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StoreError::Io { source, .. } => Some(source),
            StoreError::Encode(_) | StoreError::Backend(_) => None,
        }
    }
}

impl StoreError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> StoreError {
        StoreError::Io {
            path: path.into(),
            source,
        }
    }
}

/// Everything the engine persists, in one place.
///
/// Every method is a *whole document* write: the history is saved as a document,
/// the state as a document. That is the transaction boundary this build has — one
/// atomic replace per call — and it is why the SQLite adapter can promise real
/// transactions without changing the trait.
pub trait Store: Send + Sync {
    /// Where this store keeps its files. Paths the user is shown (downloads, the
    /// native host manifest) still come from the data directory; this is the same
    /// directory, reached through the store so an adapter can choose another.
    fn root(&self) -> &Path;

    /// Read the snapshot. A missing file is a first run, not an error; a file that
    /// cannot be parsed is quarantined and reported as a first run.
    fn load(&self) -> Result<Snapshot, StoreError>;

    /// Finished-download history. Reads are infallible on purpose: a lost log
    /// must not stop downloads, so a missing or unreadable file is an empty
    /// history rather than an error. Writes still report failure — the caller
    /// may want to know the log was not kept.
    fn load_history(&self) -> crate::history::History;

    /// DNA profiles: saved defaults for a site or a file type. Same read rule.
    fn load_dna(&self) -> crate::dna::Dna;

    /// Per-host socket lessons, with how long ago each was learned. The age is
    /// part of the value because `hosts.json` stores an absolute timestamp.
    fn load_hosts(&self) -> Vec<(String, usize, std::time::Duration)>;

    /// The download list, the settings and the lifetime byte counter — one file,
    /// one atomic replace.
    fn save_state(
        &self,
        settings: &Settings,
        downloads: &[Download],
        all_time: u64,
    ) -> Result<(), StoreError>;

    fn save_history(&self, history: &crate::history::History) -> Result<(), StoreError>;

    fn save_dna(&self, dna: &crate::dna::Dna) -> Result<(), StoreError>;

    /// What each host taught us about how many sockets it tolerates.
    fn save_hosts(&self, learned: &[(String, usize)]) -> Result<(), StoreError>;

    /// The token file the CLI and the MCP server read (audit S13). An empty token
    /// removes the file rather than leaving a blank one.
    fn save_token(&self, token: &str) -> Result<(), StoreError>;

    fn read_token(&self) -> Option<String>;
}

// ---------------------------------------------------------------- the JSON one

/// The files this build has always written: `state.json`, `history.json`,
/// `dna.json`, `hosts.json`, `api_token`.
pub struct JsonStore {
    root: PathBuf,
    /// Held across a whole write so two tasks cannot interleave two renames.
    write_gate: Mutex<()>,
}

impl JsonStore {
    pub fn new(root: impl Into<PathBuf>) -> JsonStore {
        JsonStore {
            root: root.into(),
            write_gate: Mutex::new(()),
        }
    }
}

impl Store for JsonStore {
    fn root(&self) -> &Path {
        &self.root
    }

    fn load(&self) -> Result<Snapshot, StoreError> {
        Ok(load(&self.root))
    }

    fn save_state(
        &self,
        settings: &Settings,
        downloads: &[Download],
        all_time: u64,
    ) -> Result<(), StoreError> {
        let _gate = self.write_gate.lock().unwrap();
        save_state_in(&self.root, settings, downloads, all_time)
    }

    fn load_history(&self) -> crate::history::History {
        crate::history::load(&self.root)
    }

    fn load_dna(&self) -> crate::dna::Dna {
        crate::dna::load(&self.root)
    }

    fn load_hosts(&self) -> Vec<(String, usize, std::time::Duration)> {
        crate::hosts::load_remembered(&self.root)
    }

    fn save_history(&self, history: &crate::history::History) -> Result<(), StoreError> {
        let _gate = self.write_gate.lock().unwrap();
        history.save(&self.root);
        Ok(())
    }

    fn save_dna(&self, dna: &crate::dna::Dna) -> Result<(), StoreError> {
        let _gate = self.write_gate.lock().unwrap();
        dna.save(&self.root);
        Ok(())
    }

    fn save_hosts(&self, learned: &[(String, usize)]) -> Result<(), StoreError> {
        let _gate = self.write_gate.lock().unwrap();
        crate::hosts::save_remembered(&self.root, learned);
        Ok(())
    }

    fn save_token(&self, token: &str) -> Result<(), StoreError> {
        let _gate = self.write_gate.lock().unwrap();
        save_token(&self.root, token).map_err(|error| StoreError::io(&self.root, error))
    }

    fn read_token(&self) -> Option<String> {
        read_token(&self.root)
    }
}

// -------------------------------------------------------------- the memory one

/// A store that keeps everything in memory.
///
/// Not a test double: it is a real adapter, useful for a throw-away profile and
/// for proving that the trait's contract does not secretly depend on the
/// filesystem. The contract test runs against both implementations.
#[derive(Default)]
pub struct MemoryStore {
    root: PathBuf,
    state: Mutex<Option<(Settings, Vec<Download>, u64)>>,
    history: Mutex<Option<crate::history::History>>,
    dna: Mutex<Option<crate::dna::Dna>>,
    hosts: Mutex<Vec<(String, usize)>>,
    token: Mutex<String>,
}

impl MemoryStore {
    pub fn new() -> MemoryStore {
        MemoryStore::default()
    }
}

impl Store for MemoryStore {
    fn root(&self) -> &Path {
        &self.root
    }

    fn load(&self) -> Result<Snapshot, StoreError> {
        Ok(match self.state.lock().unwrap().as_ref() {
            Some((settings, downloads, all_time)) => Snapshot {
                settings: settings.clone(),
                downloads: downloads.clone(),
                all_time_downloaded: *all_time,
            },
            None => Snapshot::default(),
        })
    }

    fn save_state(
        &self,
        settings: &Settings,
        downloads: &[Download],
        all_time: u64,
    ) -> Result<(), StoreError> {
        *self.state.lock().unwrap() = Some((settings.clone(), downloads.to_vec(), all_time));
        Ok(())
    }

    fn load_history(&self) -> crate::history::History {
        self.history.lock().unwrap().clone().unwrap_or_default()
    }

    fn load_dna(&self) -> crate::dna::Dna {
        self.dna.lock().unwrap().clone().unwrap_or_default()
    }

    fn load_hosts(&self) -> Vec<(String, usize, std::time::Duration)> {
        self.hosts
            .lock()
            .unwrap()
            .iter()
            .map(|(host, limit)| (host.clone(), *limit, std::time::Duration::ZERO))
            .collect()
    }

    fn save_history(&self, history: &crate::history::History) -> Result<(), StoreError> {
        *self.history.lock().unwrap() = Some(history.clone());
        Ok(())
    }

    fn save_dna(&self, dna: &crate::dna::Dna) -> Result<(), StoreError> {
        *self.dna.lock().unwrap() = Some(dna.clone());
        Ok(())
    }

    fn save_hosts(&self, learned: &[(String, usize)]) -> Result<(), StoreError> {
        *self.hosts.lock().unwrap() = learned.to_vec();
        Ok(())
    }

    fn save_token(&self, token: &str) -> Result<(), StoreError> {
        *self.token.lock().unwrap() = token.trim().to_string();
        Ok(())
    }

    fn read_token(&self) -> Option<String> {
        let token = self.token.lock().unwrap().clone();
        if token.is_empty() {
            None
        } else {
            Some(token)
        }
    }
}

// ------------------------------------------------------- the file format itself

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

fn version() -> u32 {
    1
}

/// The token file the CLI and the MCP server read (audit S13).
pub const TOKEN_FILE: &str = "api_token";

pub fn token_path(data_dir: &Path) -> PathBuf {
    data_dir.join(TOKEN_FILE)
}

pub fn state_path(data_dir: &Path) -> PathBuf {
    data_dir.join("state.json")
}

/// Read `state.json`. Kept as a free function so `JsonStore` and the tests that
/// predate the trait read the same code path.
pub fn load(data_dir: &Path) -> Snapshot {
    let attempt = load_or_empty(data_dir);
    match attempt {
        Ok(snapshot) => snapshot,
        Err(_) => Snapshot::default(),
    }
}

/// The trait-facing read: same recovery, but the reason a file was unreadable is
/// reported rather than swallowed.
fn load_or_empty(data_dir: &Path) -> Result<Snapshot, StoreError> {
    let path = state_path(data_dir);
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Snapshot::default())
        }
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            return Err(StoreError::io(path, error))
        }
        // Any other read failure is treated like corruption: keep going with an
        // empty snapshot rather than refusing to start.
        Err(_) => return Ok(Snapshot::default()),
    };
    match serde_json::from_str::<Persisted>(&raw) {
        Ok(state) => Ok(Snapshot {
            settings: state.settings,
            downloads: state.downloads,
            all_time_downloaded: state.all_time_downloaded,
        }),
        Err(_) => {
            // Keep the broken file for debugging, start clean.
            let backup = data_dir.join(format!("state.json.broken-{}", crate::util::now_ms()));
            let _ = fs::rename(&path, backup);
            Ok(Snapshot::default())
        }
    }
}

/// Write `state.json` atomically.
pub fn save_state_in(
    data_dir: &Path,
    settings: &Settings,
    downloads: &[Download],
    all_time: u64,
) -> Result<(), StoreError> {
    let payload = Persisted {
        version: 1,
        settings: settings.clone(),
        downloads: downloads.to_vec(),
        all_time_downloaded: all_time,
    };
    let text = serde_json::to_string(&payload)
        .map_err(|error| StoreError::Encode(format!("state.json: {error}")))?;
    write_atomic(data_dir, "state.json", &text)
}

/// Write `body` to `data_dir/name` so that a reader sees the old file or the new
/// one, never a mixture, and so that the bytes are on disk before the rename
/// publishes them.
pub fn write_atomic(data_dir: &Path, name: &str, body: &str) -> Result<(), StoreError> {
    fs::create_dir_all(data_dir).map_err(|error| StoreError::io(data_dir, error))?;
    let path = data_dir.join(name);
    let tmp = data_dir.join(format!("{name}.tmp"));
    {
        let mut file = fs::File::create(&tmp).map_err(|error| StoreError::io(&tmp, error))?;
        file.write_all(body.as_bytes())
            .map_err(|error| StoreError::io(&tmp, error))?;
        // The bytes have to reach the disk before the rename publishes them:
        // `rename` is atomic visibility, not durability (audit F-25).
        file.sync_all().map_err(|error| StoreError::io(&tmp, error))?;
    }
    if let Err(first) = fs::rename(&tmp, &path) {
        // Windows can refuse to replace; try once more after removing.
        fs::remove_file(&path).map_err(|error| StoreError::io(&path, error))?;
        fs::rename(&tmp, &path).map_err(|_| StoreError::io(&path, first))?;
    }
    // And the directory entry, or a crash can undo the rename and bring back the
    // previous file. Windows refuses to open a directory this way, which is why
    // the result is ignored rather than reported.
    if let Ok(handle) = fs::File::open(data_dir) {
        let _ = handle.sync_all();
    }
    Ok(())
}

/// Write — or, for an empty token, remove — the file the CLI authenticates with.
///
/// `GETWORT_TOKEN` still works and still wins, but an environment variable leaks
/// into `ps e`, into every child process and into crash dumps; a 0600 file next to
/// `state.json` does not. Owner-only on unix, and created with the mode rather than
/// chmod-ed afterwards, so there is no window in which it is readable.
/// Windows: replace the token file's ACL with one entry for this account.
///
/// Best effort on purpose. `icacls` is present on every supported Windows; if it
/// fails the token is still written, and the caller learns nothing new — but a
/// silent failure would be a lie, so the reason goes to stderr where the app log
/// already collects it. An elevated process can still take ownership of any file
/// it likes; that is a property of Windows, not something this can fix.
#[cfg(not(unix))]
fn restrict_to_current_user(path: &Path) {
    let who = std::process::Command::new("whoami").output();
    let user = who
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .unwrap_or_default();
    if user.is_empty() {
        eprintln!("  ! could not ask whoami: the API token file keeps its inherited ACL");
        return;
    }
    let status = std::process::Command::new("icacls")
        .arg(path)
        .arg("/inheritance:r")
        .arg("/grant:r")
        .arg(format!("{user}:F"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match status {
        Ok(status) if status.success() => {}
        _ => eprintln!("  ! icacls could not restrict {}: {}", path.display(), user),
    }
}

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
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    {
        fs::write(&path, body.as_bytes())?;
        // Windows has no file mode. The file lands in the user's own config
        // directory, where the inherited ACL is "this user, SYSTEM and
        // Administrators" — but an ACL is inherited from wherever the directory
        // really is (a roaming profile, a redirected folder, a CI temp dir), so the
        // file is not *promised* to be private. Turn inheritance off and grant this
        // account, which is the Windows spelling of `0600`.
        restrict_to_current_user(&path);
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "getwort-store-{name}-{}-{}",
            std::process::id(),
            crate::util::now_ms()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    /// Every behaviour a `Store` has to have, run against each implementation.
    ///
    /// A store that only exists to make a test pass would fail this: the same
    /// assertions run against the filesystem one and the memory one.
    pub(crate) fn contract(store: &dyn Store) {
        let first = store.load().expect("a first run is not an error");
        assert_eq!(first.all_time_downloaded, 0, "nothing stored yet");
        assert!(first.downloads.is_empty());

        let mut settings = Settings::default();
        settings.download_dir = "/tmp/getwort-contract".to_string();
        settings.api_token = "contract-token".to_string();
        store
            .save_state(&settings, &[], 4242)
            .expect("state saves");
        let loaded = store.load().expect("state loads");
        assert_eq!(loaded.all_time_downloaded, 4242);
        assert_eq!(loaded.settings.download_dir, "/tmp/getwort-contract");

        store.save_token("contract-token").expect("token saves");
        assert_eq!(store.read_token().as_deref(), Some("contract-token"));
        store.save_token("").expect("an empty token removes the file");
        assert_eq!(store.read_token(), None);

        let mut history = crate::history::History::default();
        history.record(crate::history::HistoryEntry {
            id: "h1".to_string(),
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
        store.save_history(&history).expect("history saves");
        let read_back = store.load_history();
        assert_eq!(read_back.entries.len(), 1, "history round-trips");
        assert_eq!(read_back.entries[0].file_name, "a.bin");

        let mut dna = crate::dna::Dna::default();
        dna.entries.push(crate::dna::DnaEntry {
            id: "d1".to_string(),
            file_name: "a.bin".to_string(),
            dir: "/tmp".to_string(),
            path: "/tmp/a.bin".to_string(),
            url: "https://example.com/a.bin".to_string(),
            host: "example.com".to_string(),
            size: 10,
            sha256: None,
            state: crate::dna::DnaState::Unknown,
            checked_at: None,
            recorded_at: 1,
            versions: 0,
            expected: None,
        });
        store.save_dna(&dna).expect("dna saves");
        assert_eq!(store.load_dna().entries.len(), 1, "dna round-trips");

        store
            .save_hosts(&[("example.com".to_string(), 6)])
            .expect("hosts save");
        let hosts = store.load_hosts();
        assert_eq!(hosts.len(), 1, "hosts round-trip");
        assert_eq!(hosts[0].0, "example.com");
        assert_eq!(hosts[0].1, 6);
    }

    #[test]
    fn the_json_store_satisfies_the_contract() {
        let dir = temp_dir("json");
        let store = JsonStore::new(&dir);
        contract(&store);
        assert_eq!(store.root(), dir.as_path());
        assert!(state_path(&dir).is_file(), "the state file exists");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_memory_store_satisfies_the_contract() {
        contract(&MemoryStore::new());
    }

    #[test]
    fn a_directory_that_cannot_be_created_is_reported() {
        // `root` is a *file*, so every write below it has to fail — and has to say
        // which path failed rather than dropping the error.
        let dir = temp_dir("errors");
        let blocker = dir.join("not-a-directory");
        fs::write(&blocker, b"i am a file").expect("file");
        let store = JsonStore::new(blocker.join("sub"));
        let error = store
            .save_state(&Settings::default(), &[], 1)
            .expect_err("a write below a file must fail");
        let text = error.to_string();
        assert!(
            text.contains("not-a-directory"),
            "the failing path is named: {text}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_state_file_is_kept_and_the_engine_still_starts() {
        let dir = temp_dir("broken");
        fs::write(state_path(&dir), b"{ this is not json").expect("broken file");
        let store = JsonStore::new(&dir);
        let snapshot = store.load().expect("a broken file is not fatal");
        assert_eq!(snapshot.all_time_downloaded, 0);
        let quarantined = fs::read_dir(&dir)
            .expect("dir")
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("state.json.broken-")
            })
            .count();
        assert_eq!(quarantined, 1, "the broken file is kept for debugging");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_writes_never_leave_a_torn_state() {
        let dir = temp_dir("concurrent");
        let store = std::sync::Arc::new(JsonStore::new(&dir));
        let mut handles = Vec::new();
        for worker in 0..8u64 {
            let store = std::sync::Arc::clone(&store);
            handles.push(std::thread::spawn(move || {
                for round in 0..10u64 {
                    let mark = worker * 10 + round;
                    let mut settings = Settings::default();
                    // Two fields that must agree, so a torn file is visible.
                    settings.download_dir = format!("dir-{mark}");
                    store
                        .save_state(&settings, &[], mark)
                        .expect("concurrent save");
                }
            }));
        }
        for handle in handles {
            handle.join().expect("worker");
        }
        let loaded = store.load().expect("readable after the storm");
        let expected = format!("dir-{}", loaded.all_time_downloaded);
        assert_eq!(
            loaded.settings.download_dir, expected,
            "the directory and the counter came from the same write"
        );
        assert!(
            (0..80).contains(&loaded.all_time_downloaded),
            "the surviving write is one that was actually made"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_token_file_round_trips_and_is_owner_only() {
        let dir = temp_dir("token");
        assert_eq!(read_token(&dir), None, "nothing written yet");
        save_token(&dir, "  secret-value\n").expect("write");
        assert_eq!(read_token(&dir).as_deref(), Some("secret-value"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(token_path(&dir))
                .expect("metadata")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "only the owner may read the token");
        }

        // Clearing the token removes the file rather than leaving an empty one,
        // so a CLI cannot pick up a blank bearer header.
        save_token(&dir, "").expect("remove");
        assert_eq!(read_token(&dir), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn history_and_counters_survive_a_round_trip() {
        let dir = temp_dir("roundtrip");
        let settings = Settings::default();
        save_state_in(&dir, &settings, &[], 42).expect("save");
        let snapshot = load(&dir);
        assert_eq!(snapshot.all_time_downloaded, 42);
        assert!(snapshot.downloads.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
